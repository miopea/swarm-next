//! The operator's card for merged work nobody released (ADR 0205).
//!
//! ADR 0180 tells Queen, and reminds whoever releases the work, when merged
//! work has waited past its threshold. Nothing told the operator: the row
//! "never tells the operator", so when Queen's turns were starved the work sat
//! and the operator saw nothing.
//!
//! Queen handles it first (ADR 0281): she gives the go, or records what holds
//! the release. When she has done neither for a day past the same threshold,
//! Swarm files the operator one card for that release line. Its one button,
//! Release it, is the operator's go, and it reaches the releaser as the answer
//! to a card filed for them.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;
use std::str::FromStr;

use rusqlite::{OptionalExtension, params};
use swarm_domain::{
    ControlRoomEventKind, DecisionRequestId, DecisionRequestKind, DecisionUrgency,
    ReleaseWaitTrigger, TaskId, UNMEASURED_TAIL_SECONDS, WorkerId, release_wait_duration,
    release_wait_started_at, release_wait_trigger,
};

use crate::decisions::NewDecisionRequest;
use crate::release_holds::release_is_held;
use crate::release_waits::{MAX_NAMED_TASKS, short, slow_tails, waiting_rows};
use crate::{TaskStore, TaskStoreError, insert_control_room_event};

/// How long past its threshold merged work waits before the operator gets a
/// card, and how long after Queen's latest go for it (ADR 0281).
///
/// ⚠️ THE OPERATOR'S CHOICE: "Queen handles it; card after a day". At an hour,
/// 53 cards came in seven days and all 53 were answered "Release it".
pub const RELEASE_CARD_GRACE_SECONDS: i64 = 24 * 60 * 60;

/// The card's one button (decision 2026-12-06: "Release it only").
pub const RELEASE_CARD_ACTION: &str = "Release it";

/// Why Swarm took its own card down.
pub const RELEASE_CARD_WITHDRAWAL: &str = "Swarm took this card down: the work it named \
     left Awaiting release, so there is nothing left to release.";

/// Why Swarm took its own card down when production already carries the work
/// it hangs off (ADR 0216). Other merged work in its repository may still
/// wait, and raises its own card if it does.
pub const RELEASE_CARD_SERVED_WITHDRAWAL: &str = "Swarm took this card down: a production \
     deployment recorded for the work it was filed for already carries that work's merge, \
     so it needs no release. Any other merged work here that still waits raises its own card.";

/// Why Swarm took its own card down when Queen has since recorded the task its
/// release waits for (ADR 0281).
pub const RELEASE_CARD_HELD_WITHDRAWAL: &str = "Swarm took this card down: Queen has \
     recorded the task this release waits for, so there is nothing to decide until that is \
     done. Any other merged work here that still waits raises its own card.";

/// How much of a park note the card quotes for each task.
const MAX_PARK_NOTE_CHARS: usize = 280;

/// How much of a worker's name the summary carries, so it fits its bound.
const MAX_SUMMARY_NAME_CHARS: usize = 60;

/// True while a pending release card covers the task's release line. The
/// task is aliased by `$task` and must carry `workspace`.
///
/// ONE RULE for the pass that raises Queen's row and for the rule that keeps
/// a raised row live, so they cannot disagree (as ADR 0181 does for a card on
/// the task itself).
macro_rules! release_card_holds_workspace {
    ($task:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM release_wait_cards release_card
                    JOIN decision_requests release_decision
                      ON release_decision.id = release_card.decision_id
                    WHERE release_decision.state = 'pending'
                      AND release_card.workspace = ",
            $task,
            ".workspace)"
        )
    };
}
pub(crate) use release_card_holds_workspace;

/// Whether `$decision` is a card Swarm filed here, as SQL.
///
/// It is filed for the releaser so the operator's answer reaches them, but it
/// is not their question: they are not waiting on it, and the roster must not
/// show them waiting (ADR 0205).
macro_rules! release_card {
    ($decision:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM release_wait_cards filed_card
                    WHERE filed_card.decision_id = ",
            $decision,
            ".id)"
        )
    };
}
pub(crate) use release_card;

/// One merged task the card names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseCardTask {
    pub task_id: TaskId,
    /// The stay it waits in, so the card's answer restarts this stay's wait
    /// and no other (ADR 0230).
    pub parked_sequence: i64,
    pub title: String,
    pub merge_commit: String,
    pub waited_seconds: i64,
    /// The note written when the task was parked, which is where what holds
    /// its release is recorded, if anywhere. Empty when none was written.
    pub park_note: String,
}

/// A release line whose card is due.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseCardDue {
    /// The task that has waited longest among those due. The card hangs off
    /// it, and leaving Awaiting release takes the card down.
    pub task_id: TaskId,
    pub parked_sequence: i64,
    pub task_revision: i64,
    pub workspace: String,
    pub releaser: WorkerId,
    pub releaser_name: String,
    pub releaser_named: bool,
    /// The spare worker the releaser stands in for, if any (ADR 0252).
    pub releaser_stands_in_for: Option<String>,
    pub trigger: ReleaseWaitTrigger,
    pub slow_tail_seconds: i64,
    pub slow_tail_measured: bool,
    /// Every merged task waiting in this line, longest first. The holder is
    /// first. A release carries all of them.
    pub waiting: Vec<ReleaseCardTask>,
    /// Merged tasks here whose own pending card already waits on the
    /// operator. They are not named again (ADR 0181), only counted as
    /// carried.
    pub held_for_operator: Vec<TaskId>,
    /// The unfinished tasks Queen recorded that a release here waits for, in
    /// words (ADR 0280). Work she says is held raises no card itself. Other
    /// work in its line still can, and the card then says what a release
    /// would go out without.
    pub waits_for: Vec<String>,
}

/// What filing one due card did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseCardFiling {
    Filed(DecisionRequestId),
    /// Nothing to file: the stay moved on, a card already covers the line,
    /// or nobody can receive the answer.
    Skipped,
    /// The Hive's pending decisions are at their limit. The next pass tries
    /// again.
    InboxFull,
}

/// Which pending card covers each release line (ADR 0205, schema 240).
pub(crate) fn migrate_release_cards(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS release_wait_cards (
             decision_id TEXT PRIMARY KEY REFERENCES decision_requests(id),
             task_id TEXT NOT NULL REFERENCES tasks(id),
             parked_sequence INTEGER NOT NULL,
             workspace TEXT NOT NULL,
             created_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS release_wait_cards_by_workspace
             ON release_wait_cards(workspace);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Records every task a release card names, not only the one it hangs off.
///
/// THE CARD NAMES EVERY MERGED TASK IN ITS CHECKOUT, BUT THE ANSWER USED TO
/// RESTART THE WAIT OF ONLY ONE. An answered card starts a task's wait again
/// (ADR 0181), and that was read through the decision's own task. The other
/// tasks it named kept their clocks, so the next pass found one of them due,
/// with no pending card left to hold the checkout, and filed a second card
/// naming the same tasks. The operator answered the same question twice, 20
/// seconds apart (ADR 0230).
pub(crate) fn migrate_release_card_tasks(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS release_wait_card_tasks (
             decision_id TEXT NOT NULL REFERENCES decision_requests(id),
             task_id TEXT NOT NULL REFERENCES tasks(id),
             parked_sequence INTEGER NOT NULL,
             PRIMARY KEY (decision_id, task_id)
         );
         CREATE INDEX IF NOT EXISTS release_wait_card_tasks_by_stay
             ON release_wait_card_tasks(task_id, parked_sequence);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// True when the card is one Swarm filed for merged work. Only Swarm takes it
/// down.
pub(crate) fn is_release_card(
    connection: &rusqlite::Connection,
    decision: DecisionRequestId,
) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM release_wait_cards WHERE decision_id = ?1)",
        [decision.to_string()],
        |row| row.get(0),
    )
}

/// The release lines a pending release card already covers.
pub(crate) fn workspaces_with_a_release_card(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<HashSet<String>> {
    let mut statement = connection.prepare(
        "SELECT DISTINCT card.workspace FROM release_wait_cards card
         JOIN decision_requests d ON d.id = card.decision_id
         WHERE d.state = 'pending'",
    )?;
    statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect()
}

impl TaskStore {
    /// Release lines whose merged work has waited a day past its threshold
    /// with neither a go from Queen nor her record of what holds it, and with
    /// no card yet: at most one per line (ADR 0281).
    ///
    /// The threshold is ADR 0180's, on ADR 0181's clock, so a task whose own
    /// card waits on the operator is never counted, and an answered card
    /// starts the wait again. A go she gave starts the day again: if the work
    /// has still not shipped a day later, the go did not work.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn release_cards_due(&self, now: i64) -> Result<Vec<ReleaseCardDue>, TaskStoreError> {
        let connection = self.connection()?;
        let tails = slow_tails(&connection, now)?;
        let covered = workspaces_with_a_release_card(&connection)?;
        let mut lines: HashMap<String, Vec<(crate::release_waits::WaitingRow, i64, bool)>> =
            HashMap::new();
        let mut held_for_operator: HashMap<String, Vec<TaskId>> = HashMap::new();
        for row in waiting_rows(&connection, now)? {
            if covered.contains(&row.workspace) {
                continue;
            }
            if row.held_by == "operator" {
                if let Ok(task) = TaskId::from_str(&row.task_id) {
                    held_for_operator
                        .entry(row.workspace.clone())
                        .or_default()
                        .push(task);
                }
                continue;
            }
            let waited =
                now - release_wait_started_at(row.merged_at, row.parked_at, row.restarted_at);
            let (tail, _) = tails
                .get(&row.workspace)
                .copied()
                .unwrap_or((UNMEASURED_TAIL_SECONDS, false));
            let due = !row.queen_says_what_holds_it()
                && row
                    .queen_go_at
                    .is_none_or(|go| now - go >= RELEASE_CARD_GRACE_SECONDS)
                && release_wait_trigger(
                    waited - RELEASE_CARD_GRACE_SECONDS,
                    row.others_waiting,
                    tail,
                )
                .is_some();
            lines
                .entry(row.workspace.clone())
                .or_default()
                .push((row, waited, due));
        }
        let invalid = |what: &str| {
            TaskStoreError::IntegrityFailure(format!("invalid {what} in a release card"))
        };
        let mut due_lines = Vec::new();
        for (workspace, mut rows) in lines {
            // Longest first; the earlier park breaks a tie.
            rows.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then(a.0.parked_sequence.cmp(&b.0.parked_sequence))
            });
            let Some(holder) = rows.iter().position(|(_, _, due)| *due) else {
                continue;
            };
            // The card hangs off the longest wait that is due; the rest keep
            // their order behind it.
            let head = rows.remove(holder);
            rows.insert(0, head);
            let (head, waited, _) = &rows[0];
            let (tail, measured) = tails
                .get(&workspace)
                .copied()
                .unwrap_or((UNMEASURED_TAIL_SECONDS, false));
            let trigger = release_wait_trigger(
                waited - RELEASE_CARD_GRACE_SECONDS,
                head.others_waiting,
                tail,
            )
            .ok_or_else(|| invalid("trigger"))?;
            let mut waiting = Vec::with_capacity(rows.len());
            for (row, waited, _) in &rows {
                waiting.push(ReleaseCardTask {
                    task_id: TaskId::from_str(&row.task_id).map_err(|_| invalid("task id"))?,
                    parked_sequence: row.parked_sequence,
                    title: row.task_title.clone(),
                    merge_commit: row.merge_commit.clone(),
                    waited_seconds: *waited,
                    park_note: park_note(&connection, &row.task_id, row.parked_sequence)?,
                });
            }
            due_lines.push(ReleaseCardDue {
                task_id: TaskId::from_str(&head.task_id).map_err(|_| invalid("task id"))?,
                parked_sequence: head.parked_sequence,
                task_revision: head.task_revision,
                releaser: WorkerId::from_str(&head.releaser).map_err(|_| invalid("worker id"))?,
                releaser_name: head.releaser_name.clone(),
                releaser_named: head.releaser_named,
                releaser_stands_in_for: head.releaser_stands_in_for.clone(),
                trigger,
                slow_tail_seconds: tail,
                slow_tail_measured: measured,
                waiting,
                held_for_operator: held_for_operator.remove(&workspace).unwrap_or_default(),
                waits_for: crate::release_holds::what_releases_wait_for(
                    &connection,
                    &workspace,
                    now,
                )?,
                workspace,
            });
        }
        due_lines.sort_by(|a, b| a.workspace.cmp(&b.workspace));
        Ok(due_lines)
    }

    /// Files one due card, in one transaction that first checks the stay is
    /// still the one read and that no card covers its line.
    ///
    /// The card is filed FOR the releaser: they are the requesting worker, so
    /// the operator's answer reaches them as any answer does, and they read it
    /// with `swarm_list_decisions` as the operator's ruling. Every word on it
    /// is Swarm's.
    ///
    /// # Errors
    /// Returns a persistence error. A full inbox is not one.
    pub fn file_release_card(
        &self,
        due: &ReleaseCardDue,
        now: i64,
    ) -> Result<ReleaseCardFiling, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let still_due: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks task
             JOIN release_waits wait ON wait.task_id = task.id
             WHERE task.id = ?1 AND task.state = 'awaiting_release' AND task.removed_at IS NULL
               AND task.updated_at = ?2 AND wait.parked_sequence = ?3
               AND wait.left_at IS NULL AND wait.merged_at IS NOT NULL
               AND wait.served_by IS NULL)
             AND NOT EXISTS(SELECT 1 FROM release_wait_cards card
                 JOIN decision_requests d ON d.id = card.decision_id
                 WHERE d.state = 'pending' AND card.workspace = ?4)
             AND EXISTS(SELECT 1 FROM worker_profiles w
                 WHERE w.id = ?5 AND w.archived_at IS NULL AND w.role <> 'queen')",
            params![
                due.task_id.to_string(),
                due.task_revision,
                due.parked_sequence,
                due.workspace,
                due.releaser.to_string(),
            ],
            |row| row.get(0),
        )?;
        if !still_due {
            return Ok(ReleaseCardFiling::Skipped);
        }
        let wording = card_wording(due);
        let actions = [RELEASE_CARD_ACTION.to_owned()];
        let request = NewDecisionRequest {
            requesting_worker_id: due.releaser,
            task_id: Some(due.task_id),
            kind: DecisionRequestKind::Approval,
            urgency: DecisionUrgency::Normal,
            title: &wording.title,
            summary: &wording.summary,
            reason: &wording.reason,
            risk: &wording.risk,
            evidence: &wording.evidence,
            suggested_action: RELEASE_CARD_ACTION,
            allowed_actions: &actions,
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: None,
            requested_script: None,
        };
        let id = match crate::decisions::insert_swarm_card(&transaction, &request) {
            Ok(id) => id,
            Err(TaskStoreError::DecisionInboxFull) => return Ok(ReleaseCardFiling::InboxFull),
            Err(error) => return Err(error),
        };
        transaction.execute(
            "INSERT INTO release_wait_cards
                 (decision_id, task_id, parked_sequence, workspace, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id.to_string(),
                due.task_id.to_string(),
                due.parked_sequence,
                due.workspace,
                now
            ],
        )?;
        // Every task the card names, so its answer restarts each one's wait
        // (ADR 0230). The holder is among them.
        for task in &due.waiting {
            transaction.execute(
                "INSERT OR IGNORE INTO release_wait_card_tasks
                     (decision_id, task_id, parked_sequence)
                 VALUES (?1, ?2, ?3)",
                params![
                    id.to_string(),
                    task.task_id.to_string(),
                    task.parked_sequence
                ],
            )?;
        }
        transaction.commit()?;
        Ok(ReleaseCardFiling::Filed(id))
    }

    /// Takes down every pending release card whose work has left Awaiting
    /// release: released, moved on, removed, or parked again as a new stay.
    /// Also one whose work a production deployment already carries
    /// (ADR 0216), and one whose release Queen has since recorded as waiting
    /// for another task (ADR 0281). A reason she gave in words is not read
    /// here: on work with a card open, it may say only that it waits on you.
    ///
    /// Only Swarm takes these down, and only here, so the card stays exactly
    /// as long as the wait it reports.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn withdraw_released_release_cards(&self, now: i64) -> Result<usize, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let ended = {
            let mut statement = transaction.prepare(concat!(
                "SELECT card.decision_id, CASE WHEN ended THEN 'left'
                             WHEN served THEN 'served' ELSE 'held' END FROM (
                     SELECT card.decision_id, ",
                release_is_held!("task"),
                " AS held,
                            task.id IS NULL OR task.removed_at IS NOT NULL
                            OR task.state <> 'awaiting_release'
                            OR card.parked_sequence <> (
                                SELECT MAX(latest.sequence) FROM task_activity latest
                                WHERE latest.task_id = card.task_id
                                  AND latest.kind = 'state_changed') AS ended,
                            EXISTS(SELECT 1 FROM release_waits served
                                   WHERE served.task_id = card.task_id
                                     AND served.parked_sequence = card.parked_sequence
                                     AND served.served_by IS NOT NULL) AS served
                     FROM release_wait_cards card
                     JOIN decision_requests d ON d.id = card.decision_id
                     LEFT JOIN tasks task ON task.id = card.task_id
                     WHERE d.state = 'pending') card
                 WHERE ended OR served OR held
                 ORDER BY card.decision_id",
            ))?;
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut withdrawn = 0;
        for (decision, why) in &ended {
            let reason = match why.as_str() {
                "left" => RELEASE_CARD_WITHDRAWAL,
                "served" => RELEASE_CARD_SERVED_WITHDRAWAL,
                _ => RELEASE_CARD_HELD_WITHDRAWAL,
            };
            let id = DecisionRequestId::from_str(decision).map_err(|_| {
                TaskStoreError::IntegrityFailure("invalid decision id in a release card".into())
            })?;
            withdrawn += transaction.execute(
                "UPDATE decision_requests SET state = 'withdrawn', withdrawn_at = ?2,
                     withdrawn_by_worker_id = NULL, withdrawal_reason = ?3, updated_at = ?2
                 WHERE id = ?1 AND state = 'pending'",
                params![decision, now, reason],
            )?;
            crate::decision_clarification::cancel_queued(&transaction, id)?;
        }
        if withdrawn > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(withdrawn)
    }
}

/// The note written when the task entered this stay.
fn park_note(
    connection: &rusqlite::Connection,
    task_id: &str,
    parked_sequence: i64,
) -> Result<String, TaskStoreError> {
    let note: Option<String> = connection
        .query_row(
            "SELECT note FROM task_activity WHERE task_id = ?1 AND sequence = ?2",
            params![task_id, parked_sequence],
            |row| row.get(0),
        )
        .optional()?;
    Ok(note.unwrap_or_default().trim().to_owned())
}

/// The first `limit` characters, with an ellipsis when it was cut.
pub(crate) fn excerpt(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= limit {
        flat
    } else {
        let cut = flat.chars().take(limit).collect::<String>();
        format!("{}…", cut.trim_end())
    }
}

/// The repository's name, from its workspace path.
pub(crate) fn repository(workspace: &str) -> &str {
    Path::new(workspace)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(workspace)
}

struct CardWording {
    title: String,
    summary: String,
    reason: String,
    risk: String,
    evidence: String,
}

/// Every word the operator reads. Each is a stored fact; nothing about CI on
/// the merge or Queen's go, because neither is stored (ADR 0180).
fn card_wording(due: &ReleaseCardDue) -> CardWording {
    let repo = repository(&due.workspace);
    let oldest = due.waiting.first().map_or(0, |task| task.waited_seconds);
    let releaser = excerpt(&due.releaser_name, MAX_SUMMARY_NAME_CHARS);
    let title = format!(
        "Merged work in {} has waited {} for a release",
        excerpt(repo, 120),
        release_wait_duration(oldest)
    );
    let summary = if due.waiting.len() == 1 {
        format!(
            "1 merged task in {} has waited {} for its release. Release it tells {releaser} to release it now.",
            excerpt(repo, 120),
            release_wait_duration(oldest)
        )
    } else {
        format!(
            "{} merged tasks in {} wait for a release; the oldest has waited {}. Release it tells {releaser} to release them now.",
            due.waiting.len(),
            excerpt(repo, 120),
            release_wait_duration(oldest)
        )
    };

    let summary = if due.waits_for.is_empty() {
        summary
    } else {
        format!(
            "{summary} Queen recorded that part of it waits for {}.",
            match due.waits_for.len() {
                1 => "another task".to_owned(),
                count => format!("{count} other tasks"),
            }
        )
    };

    let reason = card_reason(due);

    let risk = format!(
        "Release it is your go for this release, as Queen's would be (ADR 0131). {} releases {} the way it releases, through its own release script or deploy workflow, and that release carries every merged task above. A production slot swap, a migration, or a change to production data still asks with its own command card. If the work has already released when {} reads your answer, there is nothing to do.",
        due.releaser_name, repo, due.releaser_name
    );

    let threshold = match due.trigger {
        ReleaseWaitTrigger::HoldingOthers => {
            "unfinished work waits on it, and 30 minutes had passed since the merge".to_owned()
        }
        ReleaseWaitTrigger::SlowTail if due.slow_tail_measured => format!(
            "it waited longer than 90% of this repository's release waits in the last 30 days ({})",
            release_wait_duration(due.slow_tail_seconds)
        ),
        ReleaseWaitTrigger::SlowTail => {
            "it waited more than a day; this repository has too few measured releases to set its own threshold".to_owned()
        }
    };
    let evidence = format!(
        "Its threshold: {threshold}. Queen then had a day to give the go or record what holds it, and did neither (ADR 0281). The card stays until the work leaves Awaiting release, and then Swarm takes it down."
    );
    CardWording {
        title,
        summary,
        reason,
        risk,
        evidence,
    }
}

/// What waits, what holds each task, and who releases it.
fn card_reason(due: &ReleaseCardDue) -> String {
    let mut reason = format!(
        "Swarm filed this card, not a worker (ADR 0205). Merged work in {} has waited past its threshold, and a day later Queen has neither given a go that released it nor recorded what holds it.\n\nWaiting for this release:\n",
        due.workspace,
    );
    for task in due.waiting.iter().take(MAX_NAMED_TASKS) {
        let _ = write!(
            reason,
            "- \"{}\" ({}): merged as {}, waited {}. ",
            excerpt(&task.title, 160),
            task.task_id,
            short(&task.merge_commit),
            release_wait_duration(task.waited_seconds),
        );
        if task.park_note.is_empty() {
            reason.push_str("It was parked with no note, so nothing recorded holds it but a go.\n");
        } else {
            let _ = writeln!(
                reason,
                "Its note when it was parked: \"{}\"",
                excerpt(&task.park_note, MAX_PARK_NOTE_CHARS)
            );
        }
    }
    if due.waiting.len() > MAX_NAMED_TASKS {
        let _ = writeln!(
            reason,
            "- and {} more merged tasks in the same repository.",
            due.waiting.len() - MAX_NAMED_TASKS
        );
    }
    if !due.held_for_operator.is_empty() {
        let named = due
            .held_for_operator
            .iter()
            .take(MAX_NAMED_TASKS)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let more = if due.held_for_operator.len() > MAX_NAMED_TASKS {
            " and more"
        } else {
            ""
        };
        let _ = write!(
            reason,
            "\nAlso merged here and already on another card of yours: {named}{more}. A release here carries them too.\n"
        );
    }
    if !due.waits_for.is_empty() {
        reason.push_str("\nQueen recorded that part of it waits for:\n");
        for needed in due.waits_for.iter().take(MAX_NAMED_TASKS) {
            let _ = writeln!(reason, "- {needed}");
        }
        if due.waits_for.len() > MAX_NAMED_TASKS {
            let _ = writeln!(
                reason,
                "- and {} more.",
                due.waits_for.len() - MAX_NAMED_TASKS
            );
        }
        reason.push_str(
            "Leave this card to wait for that. Release it sends the work out without it.\n",
        );
    }
    let _ = match &due.releaser_stands_in_for {
        Some(spare) => write!(
            reason,
            "\nReleases it: {} (the main worker here, in place of {spare}, a spare worker).",
            due.releaser_name
        ),
        None => write!(
            reason,
            "\nReleases it: {} ({}).",
            due.releaser_name,
            if due.releaser_named {
                "Queen named them"
            } else {
                "its assignee; Queen named nobody else"
            }
        ),
    };
    reason
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        CommitRepositoryState, CommitVerdict, DecisionRequestState, ProviderKind,
        TaskActivityActor, TaskCommit, TaskState, WorkerSessionId,
    };

    use super::*;
    use crate::ReleaseWaitMerge;

    const WORKSPACE: &str = "/workspace/petal";
    const PARKED: i64 = 2_000_000_000;
    const MERGED: i64 = PARKED + 600;
    const MERGE_COMMIT: &str = "5c45d04c1a2b3c4d5e6f";
    const HOUR: i64 = 60 * 60;
    /// An unmeasured repository's threshold (ADR 0180): a day.
    const DAY: i64 = 24 * HOUR;
    /// How long after its merge such a repository's card is due: past the
    /// threshold, and the day Queen has to settle it (ADR 0281).
    const CARD_AFTER: i64 = DAY + RELEASE_CARD_GRACE_SECONDS + 60;

    struct Hive {
        store: TaskStore,
        worker: WorkerId,
        session: WorkerSessionId,
    }

    fn hive() -> Hive {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, WORKSPACE, false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        Hive {
            store,
            worker: worker.id,
            session,
        }
    }

    fn reviewed_task(hive: &Hive, title: &str) -> TaskId {
        let task = hive.store.create_task(title, WORKSPACE).unwrap();
        hive.store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        let task = hive.store.assign_task(task.id, hive.session).unwrap();
        hive.store
            .transition_task(task.id, TaskState::Active)
            .unwrap();
        hive.store
            .transition_task(task.id, TaskState::Review)
            .unwrap();
        hive.store
            .record_task_commits(
                task.id,
                &task.workspace,
                CommitRepositoryState::Read,
                &[TaskCommit {
                    sha: format!("{:0>12}", title.len()),
                    verdict: CommitVerdict::Present,
                    subject: title.to_owned(),
                    changed_paths: vec!["src/lib.rs".to_owned()],
                    found_in: None,
                    on_default_branch: Some(true),
                }],
                PARKED,
            )
            .unwrap();
        task.id
    }

    /// Moves the most recent state change of a task to a fixed time.
    fn at(hive: &Hive, task: TaskId, time: i64) {
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET occurred_at = ?2 WHERE sequence = (
                     SELECT MAX(sequence) FROM task_activity
                     WHERE task_id = ?1 AND kind = 'state_changed')",
                params![task.to_string(), time],
            )
            .unwrap();
    }

    /// Parks reviewed work with a note, naming a releaser or not, and records
    /// its merge.
    fn park_merged(
        hive: &Hive,
        title: &str,
        note: &str,
        releaser: Option<WorkerId>,
        merged_at: i64,
    ) -> TaskId {
        let task = reviewed_task(hive, title);
        hive.store
            .transition_task_parking(
                task,
                TaskState::AwaitingRelease,
                note,
                crate::Parking {
                    releaser,
                    ships_after: None,
                },
                &TaskActivityActor::system(),
            )
            .unwrap();
        at(hive, task, PARKED);
        let read = hive
            .store
            .release_wait_reads(merged_at)
            .unwrap()
            .into_iter()
            .find(|read| read.task_id == task)
            .expect("the stay is read");
        hive.store
            .record_release_waits(
                &[(
                    read,
                    ReleaseWaitMerge::Merged {
                        merged_at,
                        merge_commit: MERGE_COMMIT.to_owned(),
                        served_by: None,
                    },
                )],
                merged_at,
            )
            .unwrap();
        task
    }

    fn due(hive: &Hive, now: i64) -> Vec<ReleaseCardDue> {
        hive.store.release_cards_due(now).unwrap()
    }

    fn file_due(hive: &Hive, now: i64) -> Vec<DecisionRequestId> {
        due(hive, now)
            .iter()
            .filter_map(
                |line| match hive.store.file_release_card(line, now).unwrap() {
                    ReleaseCardFiling::Filed(id) => Some(id),
                    _ => None,
                },
            )
            .collect()
    }

    fn live_rows(hive: &Hive, now: i64) -> usize {
        hive.store
            .current_coordinator_attention(now)
            .unwrap()
            .into_iter()
            .filter(|row| row.kind == "merged_work_waiting_attention")
            .count()
    }

    fn raise_rows(hive: &Hive, now: i64) {
        for candidate in hive.store.merged_work_waiting_candidates(now).unwrap() {
            hive.store
                .record_merged_work_waiting_attention(&candidate, now)
                .unwrap();
        }
    }

    #[test]
    fn the_card_waits_a_day_past_the_slow_tail() {
        let hive = hive();
        park_merged(&hive, "Ship the fix", "", None, MERGED);
        assert!(
            due(&hive, MERGED + DAY + 23 * HOUR).is_empty(),
            "Queen's day"
        );
        let lines = due(&hive, MERGED + CARD_AFTER);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].trigger, ReleaseWaitTrigger::SlowTail);
        assert!(!lines[0].slow_tail_measured);
    }

    #[test]
    fn the_card_waits_a_day_past_holding_others() {
        let hive = hive();
        let merged = park_merged(&hive, "Ship the API", "", None, MERGED);
        let waiting = hive.store.create_task("Use the API", WORKSPACE).unwrap();
        hive.store
            .add_task_prerequisite(
                waiting.id,
                merged,
                "it builds on this",
                &TaskActivityActor::operator(),
                PARKED,
            )
            .unwrap();
        assert!(due(&hive, MERGED + 30 * 60 + DAY - 60).is_empty());
        let lines = due(&hive, MERGED + 30 * 60 + DAY);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].trigger, ReleaseWaitTrigger::HoldingOthers);
    }

    #[test]
    fn the_card_is_the_operators_filed_for_the_releaser_and_names_what_holds_each_task() {
        let hive = hive();
        let native = park_merged(
            &hive,
            "Ship the camera switch",
            "Held for the next store build",
            None,
            MERGED,
        );
        let later = park_merged(&hive, "Ship the fix", "", None, MERGED + 600);
        let now = MERGED + CARD_AFTER;
        let lines = due(&hive, now);
        assert_eq!(lines.len(), 1, "one card per release line");
        assert_eq!(lines[0].task_id, native, "it hangs off the longest wait");
        assert_eq!(
            lines[0]
                .waiting
                .iter()
                .map(|task| task.task_id)
                .collect::<Vec<_>>(),
            vec![native, later]
        );

        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        let card = hive.store.get_decision_request(card).unwrap();
        assert_eq!(card.requesting_worker_id, hive.worker);
        assert_eq!(card.task_id, Some(native));
        assert_eq!(card.allowed_actions, vec![RELEASE_CARD_ACTION.to_owned()]);
        assert_eq!(card.suggested_action, RELEASE_CARD_ACTION);
        assert_eq!(card.requested_command, None);
        assert!(
            card.title
                .starts_with("Merged work in petal has waited 48 h")
        );
        assert!(card.summary.contains("2 merged tasks in petal"));
        assert!(card.summary.contains("Release it tells Petal"));
        assert!(
            card.reason
                .starts_with("Swarm filed this card, not a worker")
        );
        assert!(card.reason.contains("\"Ship the camera switch\""));
        assert!(
            card.reason
                .contains("Its note when it was parked: \"Held for the next store build\"")
        );
        assert!(card.reason.contains("\"Ship the fix\""));
        assert!(card.reason.contains("parked with no note"));
        assert!(card.risk.contains("own command card"));
        let connection = hive.store.connection().unwrap();
        assert!(
            !crate::queen_grants::is_queen_card(
                &connection.unchecked_transaction().unwrap(),
                card.id
            )
            .unwrap(),
            "the operator's, never Queen's to grant"
        );
    }

    #[test]
    fn a_pending_card_holds_queens_row_for_its_repository_and_is_filed_once() {
        let hive = hive();
        let task = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let at_threshold = MERGED + DAY + 60;
        raise_rows(&hive, at_threshold);
        assert_eq!(live_rows(&hive, at_threshold), 1, "Queen is told first");

        let now = at_threshold + DAY;
        assert_eq!(file_due(&hive, now).len(), 1);
        // Filing moves the task's revision, so the raised row no longer holds
        // the line. Only the card keeps Queen from a new row for it, for this
        // task or for work merged into the line afterwards.
        park_merged(&hive, "Ship the follow-up", "", None, MERGED);
        assert!(
            hive.store
                .merged_work_waiting_candidates(now)
                .unwrap()
                .is_empty(),
            "and Queen gets no new row for the line"
        );
        // Putting the revision back, and unlinking the card from its own task,
        // shows the release card's hold on the line alone keeps the row down.
        {
            let connection = hive.store.connection().unwrap();
            let revision: i64 = connection
                .query_row(
                    "SELECT evidence_revision FROM coordinator_actions
                 WHERE kind = 'merged_work_waiting_attention' AND task_id = ?1",
                    [task.to_string()],
                    |row| row.get(0),
                )
                .unwrap();
            connection
                .execute(
                    "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
                    params![task.to_string(), revision],
                )
                .unwrap();
            connection
                .execute("DELETE FROM task_decision_links", [])
                .unwrap();
            connection
                .execute(
                    "UPDATE decision_requests SET task_id = NULL
                 WHERE id IN (SELECT decision_id FROM release_wait_cards)",
                    [],
                )
                .unwrap();
        }
        assert_eq!(live_rows(&hive, now), 0, "the operator holds the line");
        assert!(due(&hive, now + HOUR).is_empty());
        assert!(file_due(&hive, now + 2 * HOUR).is_empty(), "filed once");
    }

    #[test]
    fn the_card_goes_when_its_work_leaves_awaiting_release() {
        let hive = hive();
        let task = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let now = MERGED + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        assert_eq!(hive.store.withdraw_released_release_cards(now).unwrap(), 0);

        hive.store
            .transition_task(task, TaskState::Completed)
            .unwrap();
        assert_eq!(
            hive.store
                .withdraw_released_release_cards(now + 60)
                .unwrap(),
            1
        );
        let card = hive.store.get_decision_request(card).unwrap();
        assert_eq!(card.state, DecisionRequestState::Withdrawn);
        assert_eq!(
            card.withdrawal_reason.as_deref(),
            Some(RELEASE_CARD_WITHDRAWAL)
        );
        assert_eq!(card.withdrawn_by_worker_id, None);
        assert_eq!(
            hive.store
                .withdraw_released_release_cards(now + 120)
                .unwrap(),
            0,
            "once"
        );
    }

    /// The card goes when production is found carrying the merge of the work
    /// it hangs off, with a reason that says so, and no card is filed for that
    /// work again (ADR 0216).
    #[test]
    fn the_card_goes_when_production_already_carries_its_work() {
        let hive = hive();
        let task = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let now = MERGED + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        let deployment = hive
            .store
            .record_partial_task_deployment(task, "production", "main 3333cccc", now)
            .unwrap();
        let read = hive
            .store
            .release_wait_reads(now)
            .unwrap()
            .into_iter()
            .find(|read| read.task_id == task)
            .expect("the stay is read");
        hive.store
            .record_release_waits(
                &[(
                    read,
                    ReleaseWaitMerge::Merged {
                        merged_at: MERGED,
                        merge_commit: MERGE_COMMIT.to_owned(),
                        served_by: Some(deployment.id.clone()),
                    },
                )],
                now,
            )
            .unwrap();

        assert_eq!(
            hive.store
                .withdraw_released_release_cards(now + 60)
                .unwrap(),
            1
        );
        let card = hive.store.get_decision_request(card).unwrap();
        assert_eq!(card.state, DecisionRequestState::Withdrawn);
        assert_eq!(
            card.withdrawal_reason.as_deref(),
            Some(RELEASE_CARD_SERVED_WITHDRAWAL)
        );
        assert!(
            due(&hive, now + 2 * DAY).is_empty(),
            "nothing is due for it again"
        );
    }

    #[test]
    fn the_card_goes_when_its_work_is_parked_again_as_a_new_stay() {
        let hive = hive();
        let task = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let now = MERGED + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        hive.store.transition_task(task, TaskState::Active).unwrap();
        hive.store.transition_task(task, TaskState::Review).unwrap();
        hive.store
            .transition_task(task, TaskState::AwaitingRelease)
            .unwrap();
        assert_eq!(
            hive.store
                .withdraw_released_release_cards(now + 60)
                .unwrap(),
            1
        );
        assert_eq!(
            hive.store.get_decision_request(card).unwrap().state,
            DecisionRequestState::Withdrawn
        );
    }

    #[test]
    fn no_worker_or_queen_can_take_the_card_down() {
        let hive = hive();
        park_merged(&hive, "Ship the fix", "", None, MERGED);
        let now = MERGED + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        let queen = hive.store.ensure_queen(WORKSPACE).unwrap();
        for actor in [hive.worker, queen.id] {
            assert!(matches!(
                hive.store
                    .withdraw_decision_request(card, actor, "Not needed"),
                Err(TaskStoreError::ReleaseCardIsSwarms)
            ));
        }
        assert_eq!(
            hive.store.get_decision_request(card).unwrap().state,
            DecisionRequestState::Pending
        );
    }

    #[test]
    fn release_it_is_the_operators_answer_and_starts_the_wait_again() {
        let hive = hive();
        park_merged(&hive, "Ship the fix", "", None, MERGED);
        let now = MERGED + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        hive.store
            .resolve_decision_request(card, RELEASE_CARD_ACTION, "", "inbox_action")
            .unwrap();
        let answered = now + 60;
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE decision_requests SET resolved_at = ?2 WHERE id = ?1",
                params![card.to_string(), answered],
            )
            .unwrap();
        let card = hive.store.get_decision_request(card).unwrap();
        assert_eq!(card.state, DecisionRequestState::Resolved);
        assert_eq!(card.resolution_action.as_deref(), Some(RELEASE_CARD_ACTION));
        assert_eq!(card.granted_by_queen, None);

        assert!(
            due(&hive, answered + HOUR).is_empty(),
            "the releaser has the operator's go; the wait starts again"
        );
        assert_eq!(
            due(&hive, answered + CARD_AFTER).len(),
            1,
            "and if it still waits past the threshold and the day, the operator hears again"
        );
    }

    /// The card names every merged task in its checkout, but its answer used
    /// to restart the wait of only the one it hangs off. The next pass then
    /// found the other due with no pending card left and filed a second card
    /// naming the same tasks, in the same second the operator answered the
    /// first (ADR 0230).
    #[test]
    fn one_answer_restarts_the_wait_of_every_task_its_card_names() {
        let hive = hive();
        let first = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let second = park_merged(&hive, "Ship the other fix", "", None, MERGED + HOUR);
        let now = MERGED + HOUR + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card for the checkout");
        };
        assert!(
            file_due(&hive, now + 5).is_empty(),
            "a second pass close behind files nothing while the card waits"
        );
        // Scoped: the store's other calls need this connection back.
        let mut named: Vec<String> = {
            let connection = hive.store.connection().unwrap();
            let mut statement = connection
                .prepare("SELECT task_id FROM release_wait_card_tasks WHERE decision_id = ?1")
                .unwrap();
            statement
                .query_map([card.to_string()], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        named.sort();
        let mut both = vec![first.to_string(), second.to_string()];
        both.sort();
        assert_eq!(named, both, "the card records both tasks it names");

        hive.store
            .resolve_decision_request(card, RELEASE_CARD_ACTION, "", "inbox_action")
            .unwrap();
        let answered = now + 60;
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE decision_requests SET resolved_at = ?2 WHERE id = ?1",
                params![card.to_string(), answered],
            )
            .unwrap();
        for pass in [answered, answered + 20, answered + HOUR] {
            assert!(
                file_due(&hive, pass).is_empty(),
                "the answer covers both tasks, so no pass files another card"
            );
        }
        let again = file_due(&hive, answered + CARD_AFTER);
        assert_eq!(
            again.len(),
            1,
            "both still waiting past the threshold raise one card again, not two"
        );
    }

    /// Swarm taking a card down is not the operator's answer: the other work
    /// it named still waits, and raises its own card at once (ADR 0216).
    #[test]
    fn a_card_swarm_takes_down_leaves_the_other_task_due() {
        let hive = hive();
        let first = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let second = park_merged(&hive, "Ship the other fix", "", None, MERGED + HOUR);
        let now = MERGED + HOUR + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card for the checkout");
        };
        let deployment = hive
            .store
            .record_partial_task_deployment(first, "production", "main 3333cccc", now)
            .unwrap();
        let read = hive
            .store
            .release_wait_reads(now)
            .unwrap()
            .into_iter()
            .find(|read| read.task_id == first)
            .expect("the stay is read");
        hive.store
            .record_release_waits(
                &[(
                    read,
                    ReleaseWaitMerge::Merged {
                        merged_at: MERGED,
                        merge_commit: MERGE_COMMIT.to_owned(),
                        served_by: Some(deployment.id.clone()),
                    },
                )],
                now,
            )
            .unwrap();
        assert_eq!(
            hive.store
                .withdraw_released_release_cards(now + 60)
                .unwrap(),
            1
        );
        let card = hive.store.get_decision_request(card).unwrap();
        assert_eq!(card.state, DecisionRequestState::Withdrawn);

        let lines = due(&hive, now + 120);
        assert_eq!(lines.len(), 1, "the other task is due at once");
        assert_eq!(lines[0].task_id, second);
    }

    fn hold(hive: &Hive, task: TaskId, whole_release: bool) -> TaskId {
        let strings = hive
            .store
            .create_task("Write the strings", "/workspace/fern")
            .unwrap();
        hive.store
            .hold_release(
                task,
                &crate::ReleaseHold {
                    needed: strings.id,
                    whole_release,
                    reason: "its strings",
                },
                &TaskActivityActor::operator(),
                PARKED,
            )
            .unwrap();
        strings.id
    }

    /// Queen has said what the release waits for, so there is nothing to ask
    /// (ADR 0281). The card comes a day after that ends.
    #[test]
    fn a_release_queen_says_is_held_files_no_card_until_that_ends() {
        let hive = hive();
        let swap = park_merged(&hive, "The swap", "", None, MERGED);
        let strings = hold(&hive, swap, true);
        assert!(due(&hive, MERGED + 10 * DAY).is_empty(), "however long");

        hive.store
            .transition_task(strings, TaskState::Abandoned)
            .unwrap();
        let ended = MERGED + 10 * DAY;
        hive.store.end_release_holds(ended).unwrap();
        assert!(
            due(&hive, ended + DAY).is_empty(),
            "the wait starts at its end"
        );
        assert_eq!(due(&hive, ended + CARD_AFTER).len(), 1);
    }

    /// Work in the same line that nothing holds still raises its card, which
    /// says what a release would go out without.
    #[test]
    fn a_card_beside_held_work_says_what_that_waits_for() {
        let hive = hive();
        let swap = park_merged(&hive, "The swap", "", None, MERGED);
        let fix = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let strings = hold(&hive, swap, false);
        let now = MERGED + CARD_AFTER;
        let lines = due(&hive, now);
        assert_eq!(lines[0].task_id, fix, "it hangs off the work nothing holds");
        assert_eq!(
            lines[0].waits_for,
            [format!("\"Write the strings\" ({strings}): draft")]
        );
        let card = file_due(&hive, now)[0];
        let card = hive.store.get_decision_request(card).unwrap();
        assert!(
            card.summary
                .ends_with("Queen recorded that part of it waits for another task."),
            "{}",
            card.summary
        );
        assert!(
            card.reason.contains(&format!(
                "Queen recorded that part of it waits for:\n- \"Write the strings\" ({strings}): \
                 draft\nLeave this card to wait for that. Release it sends the work out without it."
            )),
            "{}",
            card.reason
        );
    }

    /// A card already up goes once she records the task its release waits for.
    #[test]
    fn the_card_goes_when_queen_records_what_the_release_waits_for() {
        let hive = hive();
        let swap = park_merged(&hive, "The swap", "", None, MERGED);
        let now = MERGED + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        hold(&hive, swap, false);
        assert_eq!(
            hive.store
                .withdraw_released_release_cards(now + 60)
                .unwrap(),
            1
        );
        let card = hive.store.get_decision_request(card).unwrap();
        assert_eq!(
            card.withdrawal_reason.as_deref(),
            Some(RELEASE_CARD_HELD_WITHDRAWAL)
        );
        assert!(due(&hive, now + 10 * DAY).is_empty(), "and none follows it");
    }

    /// A reason she recorded in words holds the card off as a task does, until
    /// the operator's answer starts the wait again: what she wrote before that
    /// says nothing about the wait after it.
    #[test]
    fn a_reason_in_words_holds_the_card_off_until_the_wait_starts_again() {
        let hive = hive();
        let task = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let recorded = MERGED + DAY + HOUR;
        {
            let connection = hive.store.connection().unwrap();
            connection
                .execute(
                    "INSERT INTO queen_task_review_receipts
                         (task_id, run_id, kind, accepted_revision, input_payload,
                          recorded_sequence, recorded_at, times_seen, first_seen_at)
                     VALUES (?1, 'run', 'external_condition', ?3, '{}',
                             (SELECT MAX(sequence) FROM task_activity), ?2, 1, ?2)",
                    params![task.to_string(), recorded, "a".repeat(64)],
                )
                .unwrap();
        }
        assert!(due(&hive, MERGED + 10 * DAY).is_empty());

        // The operator answers another card on it, later than her reason.
        let answered = recorded + HOUR;
        let actions = vec!["Go on".to_owned()];
        let card = hive
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: hive.worker,
                task_id: Some(task),
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "The store approved it",
                summary: "Go on?",
                reason: "Fixture.",
                risk: "",
                evidence: "",
                suggested_action: "",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        hive.store
            .resolve_decision_request(card.id, "Go on", "", "inbox_action")
            .unwrap();
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE decision_requests SET resolved_at = ?2 WHERE id = ?1",
                params![card.id.to_string(), answered],
            )
            .unwrap();
        assert!(due(&hive, answered + DAY).is_empty());
        assert_eq!(due(&hive, answered + CARD_AFTER).len(), 1);
    }

    /// Her go starts the day again. Work still here a day later was not
    /// released by it, so the operator hears.
    #[test]
    fn queens_go_starts_the_day_again() {
        let hive = hive();
        let task = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let go = MERGED + CARD_AFTER - HOUR;
        {
            let connection = hive.store.connection().unwrap();
            connection
                .execute(
                    "INSERT INTO task_messages
                         (id, task_id, sender, recipient, recipient_worker_id, body, created_at)
                     VALUES ('go', ?1, 'queen', 'worker', ?2, 'GO: ./release.sh', ?3)",
                    params![task.to_string(), hive.worker.to_string(), go],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO queen_go_commands
                         (message_id, task_id, worker_id, session_id, command, kind, created_at)
                     VALUES ('go', ?1, ?2, 's', './release.sh', 'deploy', ?3)",
                    params![task.to_string(), hive.worker.to_string(), go],
                )
                .unwrap();
        }
        assert!(
            due(&hive, MERGED + CARD_AFTER).is_empty(),
            "she gave it an hour ago"
        );
        assert!(due(&hive, go + DAY - 60).is_empty());
        assert_eq!(due(&hive, go + DAY).len(), 1);
    }

    #[test]
    fn a_named_releaser_is_who_the_card_is_for() {
        let hive = hive();
        let lark = hive
            .store
            .create_worker(
                "Lark",
                ProviderKind::ClaudeCode,
                "/workspace/lark",
                false,
                2,
            )
            .unwrap();
        park_merged(
            &hive,
            "Ship the fix",
            "Lark releases this line",
            Some(lark.id),
            MERGED,
        );
        let now = MERGED + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        let card = hive.store.get_decision_request(card).unwrap();
        assert_eq!(card.requesting_worker_id, lark.id);
        assert!(
            card.reason
                .contains("Releases it: Lark (Queen named them).")
        );
    }

    /// A card for a spare worker's release is filed for its repository's
    /// main worker, so pressing Release it wakes a worker Swarm wakes (ADR
    /// 0252). This holds when Queen named the spare worker too.
    #[test]
    fn a_spare_releasers_card_is_filed_for_the_main_worker() {
        let hive = hive();
        let spare = hive
            .store
            .create_worker(
                "Petal 2",
                ProviderKind::ClaudeCode,
                "/workspace/petal-2",
                false,
                2,
            )
            .unwrap();
        for worker in [hive.worker, spare.id] {
            hive.store
                .set_worker_repository(worker, Some("petal"))
                .unwrap();
        }
        park_merged(
            &hive,
            "Ship the fix",
            "Petal 2 releases this line",
            Some(spare.id),
            MERGED,
        );
        let now = MERGED + CARD_AFTER;
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        let card = hive.store.get_decision_request(card).unwrap();
        assert_eq!(card.requesting_worker_id, hive.worker);
        assert!(
            card.reason.contains(
                "Releases it: Petal (the main worker here, in place of Petal 2, a spare worker)."
            ),
            "{}",
            card.reason
        );
    }

    #[test]
    fn the_releaser_is_not_shown_waiting_on_the_operator() {
        let hive = hive();
        park_merged(&hive, "Ship the fix", "", None, MERGED);
        let [card] = file_due(&hive, MERGED + CARD_AFTER)[..] else {
            panic!("one card is filed");
        };
        let card = hive.store.get_decision_request(card).unwrap();
        assert_eq!(card.requesting_worker_id, hive.worker);
        assert!(
            !hive
                .store
                .workers_awaiting_operator()
                .unwrap()
                .contains(&hive.worker),
            "the card is the operator's to answer, not a question the releaser waits on"
        );
    }

    #[test]
    fn work_on_another_operator_card_is_carried_not_named() {
        let hive = hive();
        let due_task = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let held = park_merged(&hive, "Migrate the table", "", None, MERGED);
        let actions = vec!["Run it".to_owned()];
        hive.store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: hive.worker,
                task_id: Some(held),
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Run the migration",
                summary: "The production step needs your yes.",
                reason: "It migrates production.",
                risk: "A migration is hard to undo.",
                evidence: "Staging ran it.",
                suggested_action: "Run it",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        let now = MERGED + CARD_AFTER;
        let lines = due(&hive, now);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].task_id, due_task);
        assert_eq!(lines[0].waiting.len(), 1, "not named again");
        assert_eq!(lines[0].held_for_operator, vec![held]);
        let [card] = file_due(&hive, now)[..] else {
            panic!("one card is filed");
        };
        let card = hive.store.get_decision_request(card).unwrap();
        assert!(card.reason.contains(&format!(
            "already on another card of yours: {held}. A release here carries them too."
        )));
    }

    #[test]
    fn a_full_inbox_defers_the_card_to_the_next_pass() {
        let hive = hive();
        park_merged(&hive, "Ship the fix", "", None, MERGED);
        let now = MERGED + CARD_AFTER;
        {
            let mut connection = hive.store.connection().unwrap();
            let transaction = connection.transaction().unwrap();
            for index in 0..crate::decisions::MAX_PENDING_DECISIONS {
                transaction
                    .execute(
                        "INSERT INTO decision_requests
                             (id, hive_id, requesting_worker_id, kind, urgency, title, reason,
                              risk, evidence, suggested_action, allowed_actions, summary)
                         SELECT ?1, l.hive_id, ?2, 'input', 'normal', 'Filler', 'Filler',
                                '', '', '', '[]', 'Filler'
                         FROM local_hive_identity l WHERE l.singleton = 1",
                        params![format!("filler-{index}"), hive.worker.to_string()],
                    )
                    .unwrap();
            }
            transaction.commit().unwrap();
        }
        let lines = due(&hive, now);
        assert_eq!(
            hive.store.file_release_card(&lines[0], now).unwrap(),
            ReleaseCardFiling::InboxFull
        );
        let carded: i64 = hive
            .store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM release_wait_cards", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(carded, 0, "nothing half-written");

        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE decision_requests SET state = 'withdrawn', withdrawn_at = ?1
                 WHERE id = 'filler-0'",
                [now],
            )
            .unwrap();
        assert_eq!(file_due(&hive, now + 60).len(), 1, "the next pass files it");
    }

    #[test]
    fn a_stay_that_moved_on_after_the_read_files_nothing() {
        let hive = hive();
        let task = park_merged(&hive, "Ship the fix", "", None, MERGED);
        let now = MERGED + CARD_AFTER;
        let lines = due(&hive, now);
        hive.store.transition_task(task, TaskState::Active).unwrap();
        assert_eq!(
            hive.store.file_release_card(&lines[0], now).unwrap(),
            ReleaseCardFiling::Skipped
        );
        let pending: i64 = hive
            .store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM decision_requests WHERE state = 'pending'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, 0);
    }
}
