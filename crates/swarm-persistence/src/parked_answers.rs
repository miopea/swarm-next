//! What becomes of blocked work when the operator answers the card it waited
//! on (ADR 0281).
//!
//! Most of it comes back by itself: a block that waited for the card waits for
//! nothing once it is answered, and the coordination pass returns it. What is
//! left is a block nothing would ever bring back, such as a wait on Queen that
//! the operator's answer overtook. It goes back to the queue too, and the
//! morning notice says so. Only an answer that itself says to wait is asked
//! about, once for everything it stopped.

use std::fmt::Write as _;
use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use swarm_domain::{
    ControlRoomEventKind, DecisionRequest, DecisionRequestId, DecisionRequestKind, DecisionUrgency,
    TaskActivityActor, TaskId, TaskWait, TaskWaitKind,
};

use crate::decisions::NewDecisionRequest;
use crate::release_cards::excerpt;
use crate::task_waits::{
    block_entered_from_draft, typed_wait_holds, wait_block_entry, wait_cleared,
};
use crate::{TaskStore, TaskStoreError, insert_control_room_event};

/// The title of the one card Swarm files about work an answer stopped. It
/// also marks the card as Swarm's own, so its answer is never asked about.
pub const PARKED_WORK_QUESTION_TITLE: &str = "Work left parked by an answer";

/// Sends the work on, whatever the first answer said.
pub const RELEASE_PARKED_WORK_ACTION: &str = "Release them to the queue";

/// Leaves the work where it is. Queen gives it its date.
pub const KEEP_PARKED_WORK_ACTION: &str = "Keep them parked and set a revisit date";

/// How the note on work this returned begins, which is what the morning
/// notice looks for.
const RETURNED_BY_AN_ANSWER: &str = "Back in the queue after the operator's answer";

/// The most tasks the card names. The rest are counted.
const MAX_NAMED_TASKS: usize = 12;

/// How much of a title and of an answer the card and the notes quote.
const MAX_QUOTED_CHARS: usize = 120;

/// How much of the one task's title the summary holds. A summary is at most
/// 400 bytes, and a character can be four of them.
const MAX_SUMMARY_TITLE_CHARS: usize = 60;

/// A blocked task whose last gate was a card the operator has answered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeftParked {
    pub task: TaskId,
    /// Whether its own wait ended with the answer, so the coordination pass
    /// brings it back by itself.
    pub comes_back: bool,
}

/// The blocked work `decision`'s answer has left with no gate.
///
/// ⚠️ TWO WAYS TO BE GATED, AND ONLY ONE OF THEM IS A LINK ROW. A decision
/// carries its own task, its primary one, and adding a link for that task
/// writes nothing. The membership view reads both.
///
/// Left out: a task another open card, an unfinished task or a date still
/// holds; a wait that names who ends it, such as something the operator said
/// they would do themselves or an outside party with its Recheck;
/// and a block entered from Draft, which goes back to Queen (ADR 0152).
fn left_parked(
    connection: &Connection,
    decision: DecisionRequestId,
) -> Result<Vec<LeftParked>, TaskStoreError> {
    let mut statement = connection.prepare(concat!(
        "SELECT t.id, EXISTS(SELECT 1 FROM task_waits w
                WHERE w.task_id = t.id AND w.block_sequence = ",
        wait_block_entry!(),
        " AND ",
        wait_cleared!(),
        ")
         FROM tasks t
         WHERE t.id IN (SELECT task_id FROM task_decision_membership WHERE decision_id = ?1)
           AND t.state = 'blocked' AND t.removed_at IS NULL AND t.blocked_until IS NULL
           AND NOT EXISTS (SELECT 1 FROM task_decision_membership m
                           JOIN decision_requests d ON d.id = m.decision_id
                           WHERE m.task_id = t.id AND d.state = 'pending')
           AND NOT EXISTS (SELECT 1 FROM task_prerequisites p
                           JOIN tasks upstream ON upstream.id = p.prerequisite_id
                           WHERE p.task_id = t.id AND upstream.removed_at IS NULL
                             AND upstream.state NOT IN ('completed', 'abandoned'))
           AND NOT ",
        typed_wait_holds!("t", "unixepoch()"),
        " AND NOT ",
        block_entered_from_draft!(),
        " ORDER BY t.id",
    ))?;
    statement
        .query_map([decision.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
        })?
        .map(|row| {
            let (task, comes_back) = row?;
            Ok(LeftParked {
                task: TaskId::from_str(&task).map_err(|_| {
                    TaskStoreError::IntegrityFailure("unreadable task id on a parked block".into())
                })?,
                comes_back,
            })
        })
        .collect()
}

/// What the operator just answered, read inside the transaction that records
/// the answer.
pub(crate) struct Answered<'a> {
    pub(crate) id: DecisionRequestId,
    pub(crate) action: &'a str,
    pub(crate) note: &'a str,
}

/// Settles the work an answer stops, in the transaction that records it.
///
/// ⚠️ IN THE SAME TRANSACTION, because the coordination pass brings back work
/// whose card is answered, and wakes for the answer. Filed afterwards, the
/// question raced it: of 132 answers in 21 days, 13 were asked about work that
/// would have come back a moment later.
///
/// # Errors
/// Returns a persistence error. The caller must not let one undo the
/// operator's answer.
pub(crate) fn settle_in_the_answer(
    transaction: &Transaction<'_>,
    answered: &Answered<'_>,
) -> Result<(), TaskStoreError> {
    let title: String = transaction.query_row(
        "SELECT title FROM decision_requests WHERE id = ?1",
        [answered.id.to_string()],
        |row| row.get(0),
    )?;
    if title == PARKED_WORK_QUESTION_TITLE {
        // Never asked about again: that is the loop the operator reported on
        // 2026-09-21, when four of these came back within seventeen seconds.
        return if answered.action == KEEP_PARKED_WORK_ACTION {
            keep_parked(transaction, answered.id)
        } else {
            Ok(())
        };
    }
    if swarm_domain::answer_says_to_wait(answered.action, answered.note) {
        ask_whether_it_waits(transaction, answered, &title)?;
    }
    Ok(())
}

/// Files the one card about everything an answer that says to wait has
/// stopped. While it is open it is what that work waits on.
fn ask_whether_it_waits(
    transaction: &Transaction<'_>,
    answered: &Answered<'_>,
    title: &str,
) -> Result<(), TaskStoreError> {
    let parked = left_parked(transaction, answered.id)?;
    let Some(first) = parked.first() else {
        return Ok(());
    };
    let queen: Option<String> = transaction
        .query_row(
            "SELECT id FROM worker_profiles WHERE role = 'queen' AND archived_at IS NULL
             ORDER BY created_at, id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    // With no Queen to file it for, the work goes back to the queue instead.
    let Some(queen) = queen else {
        return Ok(());
    };
    let queen = crate::parse_domain_id(&queen)?;
    let names = parked
        .iter()
        .map(|left| {
            transaction.query_row(
                "SELECT title FROM tasks WHERE id = ?1",
                [left.task.to_string()],
                |row| row.get::<_, String>(0),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let (what, them, stay) = match names.as_slice() {
        [only] => (
            format!("\"{}\"", excerpt(only, MAX_SUMMARY_TITLE_CHARS)),
            "it",
            "it stays",
        ),
        several => (format!("{} tasks", several.len()), "them", "they stay"),
    };
    let summary = format!(
        "Your answer says to wait, and {what} stopped on that question. Release {them} now, or \
         keep {them} parked and Queen gives the date."
    );
    let mut reason = format!(
        "You answered \"{}\" with \"{}\".",
        excerpt(title, MAX_QUOTED_CHARS),
        excerpt(answered.action, MAX_QUOTED_CHARS)
    );
    if !answered.note.trim().is_empty() {
        let _ = write!(
            reason,
            " Your note: \"{}\"",
            excerpt(answered.note, 2 * MAX_QUOTED_CHARS)
        );
    }
    reason.push_str("\n\nStopped on it:\n");
    for (left, name) in parked.iter().zip(&names).take(MAX_NAMED_TASKS) {
        let _ = writeln!(
            reason,
            "- {} ({})",
            excerpt(name, MAX_QUOTED_CHARS),
            left.task
        );
    }
    if parked.len() > MAX_NAMED_TASKS {
        let _ = writeln!(reason, "- and {} more", parked.len() - MAX_NAMED_TASKS);
    }
    let actions = [
        RELEASE_PARKED_WORK_ACTION.to_owned(),
        KEEP_PARKED_WORK_ACTION.to_owned(),
    ];
    let card = crate::decisions::insert_swarm_card(
        transaction,
        &NewDecisionRequest {
            requesting_worker_id: queen,
            task_id: Some(first.task),
            kind: DecisionRequestKind::Input,
            urgency: DecisionUrgency::Normal,
            title: PARKED_WORK_QUESTION_TITLE,
            summary: &summary,
            reason: &reason,
            risk: &format!("Nothing is lost while you decide: {stay} parked."),
            evidence: "Swarm filed this, not a worker. It asks only when an answer itself says to \
                       wait; after any other answer the work goes back to the queue (ADR 0281).",
            suggested_action: KEEP_PARKED_WORK_ACTION,
            allowed_actions: &actions,
            // Neither button is the operator doing the work themselves.
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: None,
            requested_script: None,
        },
    )?;
    // Every task it names waits on it, so one answer settles them all.
    // The first is the card's own task, which needs no link.
    for left in parked.iter().skip(1) {
        transaction.execute(
            "INSERT OR IGNORE INTO task_decision_links
                 (task_id, decision_id, reason, actor_kind, actor_id, created_at)
             VALUES (?1, ?2, 'Stopped by an answer that says to wait.', 'operator', NULL,
                     unixepoch())",
            params![left.task.to_string(), card.to_string()],
        )?;
    }
    Ok(())
}

/// The operator chose to keep the work of their answer parked. Each task then
/// waits on Queen for its date, so it has somebody who owes it one. Its old
/// wait was the card, which would have brought it back at once.
fn keep_parked(
    transaction: &Transaction<'_>,
    card: DecisionRequestId,
) -> Result<(), TaskStoreError> {
    for left in left_parked(transaction, card)? {
        let block: i64 = transaction.query_row(
            concat!(
                "SELECT ",
                wait_block_entry!(),
                " FROM tasks t WHERE t.id = ?1"
            ),
            [left.task.to_string()],
            |row| row.get(0),
        )?;
        let needs = format!(
            "the date this comes back, or what it waits for. The operator chose to keep it \
             parked, on decision {card}, which says what they answered first"
        );
        transaction.execute(
            "DELETE FROM task_waits WHERE task_id = ?1 AND block_sequence = ?2",
            params![left.task.to_string(), block],
        )?;
        crate::task_waits::record_block_wait(
            transaction,
            left.task,
            block,
            Some(&TaskWait {
                kind: TaskWaitKind::Queen,
                needs: needs.clone(),
                party: None,
                resume_at: None,
            }),
            &TaskActivityActor::operator(),
        )?;
        transaction.execute(
            "UPDATE tasks SET updated_at = unixepoch() WHERE id = ?1",
            [left.task.to_string()],
        )?;
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
             VALUES (?1, 'noted', ?2, 'operator', NULL)",
            params![
                left.task.to_string(),
                format!("Kept parked by the operator. It now waits on Queen for {needs}.")
            ],
        )?;
        insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    }
    Ok(())
}

/// The work an answer put back in the queue in the window, for the morning
/// notice: one line a task.
pub(crate) fn summary_lines(
    transaction: &Transaction<'_>,
    from: i64,
    to: i64,
) -> Result<Vec<String>, TaskStoreError> {
    let mut statement = transaction.prepare(
        "SELECT t.title, (SELECT d.title FROM task_decision_membership m
                          JOIN decision_requests d ON d.id = m.decision_id
                          WHERE m.task_id = t.id AND instr(back.note, d.id) > 0 LIMIT 1)
         FROM task_activity back JOIN tasks t ON t.id = back.task_id
         WHERE back.kind = 'state_changed' AND back.from_state = 'blocked'
           AND back.to_state = 'ready' AND back.actor_kind = 'system'
           AND back.occurred_at >= ?1 AND back.occurred_at < ?2
           AND substr(back.note, 1, length(?3)) = ?3
         ORDER BY back.sequence",
    )?;
    statement
        .query_map(params![from, to, RETURNED_BY_AN_ANSWER], |row| {
            let task = excerpt(&row.get::<_, String>(0)?, crate::daily_notices::LINE_TITLE);
            let card: Option<String> = row.get(1)?;
            Ok(match card {
                Some(card) => format!(
                    "- {task}: you answered \"{}\".",
                    excerpt(&card, crate::daily_notices::LINE_TITLE)
                ),
                None => format!("- {task}."),
            })
        })?
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

impl TaskStore {
    /// The blocked work the operator's answer to `decision` left with nothing
    /// to end its block: no open card, unfinished task, date or named party.
    ///
    /// ⚠️ NOTHING ABOUT THESE TASKS CHANGES WHEN THE ANSWER ARRIVES, which is
    /// why nothing used to notice. On 2026-09-09 five tasks were linked to one
    /// pending card, it was answered seven hours later, and they sat invisible
    /// afterwards.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn work_left_parked_by(
        &self,
        decision: DecisionRequestId,
    ) -> Result<Vec<LeftParked>, TaskStoreError> {
        left_parked(&*self.connection()?, decision)
    }

    /// The note on work an answer puts back in the queue. The worker reads the
    /// answer from it, and the morning notice finds it by it.
    #[must_use]
    pub fn returned_by_an_answer_note(answered: &DecisionRequest) -> String {
        let title = excerpt(&answered.title, MAX_QUOTED_CHARS);
        let said = match answered.resolution_action.as_deref() {
            Some(action) if action != crate::decisions::OPERATOR_DISMISS_ACTION => format!(
                "answered \"{title}\" with \"{}\"",
                excerpt(action, MAX_QUOTED_CHARS)
            ),
            _ => format!("dismissed \"{title}\""),
        };
        format!(
            "{RETURNED_BY_AN_ANSWER}: they {said} (decision {}), and nothing else would have \
             brought this back. Read the answer before going on. If it still needs what it \
             waited for, block it on that again.",
            answered.id
        )
    }
}
