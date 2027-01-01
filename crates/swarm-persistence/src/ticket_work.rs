//! A ticket is done when the work it asked for is live (ADR 0347).
//!
//! A task that answered a ticket by finding the cause completes with nothing
//! built, and the fix goes on in tasks of its own. The ticket's resolution was
//! offered at once, beside a reply saying the fix was not in place, and nobody
//! was asked to answer again once it was.
//!
//! The tasks a ticket's work goes on in are the ones its handoff named in a
//! Split line (ADR 0227), and open tasks filed since that name the ticket or
//! its task. Both are kept as split links on the ticket's own task, so one
//! list holds its resolution, shows on the card and is closed by the board.

use rusqlite::{Connection, Transaction, params};
use swarm_domain::{TaskId, TaskSplitPiece};

use crate::{TaskStore, TaskStoreError, parse_domain_id};

/// How long a finished ticket's card waits for the reply Swarm is writing.
/// Read from the clock, so a writer that never runs delays the card only.
macro_rules! reply_writing_limit {
    () => {
        "600"
    };
}

/// When `piece`, a task that shipped in a release, was first shown to be in
/// production: by its own record, or by a later production deployment of the
/// same project, which carries it. NULL until then, and for a task no release
/// closed. A project's checkouts differ only in a trailing number.
macro_rules! piece_reached_production {
    () => {
        "(SELECT MIN(live.recorded_at) FROM task_deployments shipped
          JOIN task_deployments live ON live.environment LIKE 'production%'
          JOIN tasks carrier ON carrier.id = live.task_id
          WHERE shipped.task_id = piece.id AND shipped.environment LIKE 'release%'
            AND (live.task_id = piece.id
                 OR (live.deployed_at >= shipped.deployed_at
                     AND rtrim(carrier.workspace, '-0123456789')
                         = rtrim(piece.workspace, '-0123456789'))))"
    };
}

/// Whether `piece` is work that is not live. A release completes a task when it
/// is tagged, minutes before production runs it, so on a project that goes on
/// to production the ticket waits for that record too (ADR 0350). A project
/// that records none in 30 days has no such step to wait for.
macro_rules! piece_not_live {
    () => {
        concat!(
            "(piece.state NOT IN ('completed', 'abandoned')
              OR (piece.state = 'completed'
                  AND EXISTS (SELECT 1 FROM task_deployments shipped
                              WHERE shipped.task_id = piece.id
                                AND shipped.environment LIKE 'release%')
                  AND ",
            crate::ticket_work::piece_reached_production!(),
            " IS NULL
                  AND EXISTS (SELECT 1 FROM task_deployments went
                              JOIN task_deployments first ON first.task_id = went.task_id
                               AND first.environment LIKE 'release%'
                              JOIN tasks kin ON kin.id = went.task_id
                              WHERE went.environment LIKE 'production%'
                                AND went.recorded_at > unixepoch() - 2592000
                                AND rtrim(kin.workspace, '-0123456789')
                                    = rtrim(piece.workspace, '-0123456789'))))"
        )
    };
}
pub(crate) use {piece_not_live, piece_reached_production};

/// Work of task `$task`'s ticket that is not live yet.
macro_rules! ticket_work_open {
    ($task:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM task_splits work JOIN tasks piece ON piece.id = work.piece_task_id
                     WHERE work.task_id = ",
            $task,
            " AND piece.removed_at IS NULL AND ",
            crate::ticket_work::piece_not_live!(),
            ")"
        )
    };
}
pub(crate) use ticket_work_open;

/// When the last of a ticket's work closed and was live, or NULL when it had none.
macro_rules! ticket_work_closed_at {
    ($task:literal) => {
        concat!(
            "(SELECT MAX(MAX(closed.occurred_at, COALESCE(",
            crate::ticket_work::piece_reached_production!(),
            ", 0))) FROM task_splits work
              JOIN tasks piece ON piece.id = work.piece_task_id AND piece.removed_at IS NULL
              JOIN task_activity closed ON closed.task_id = piece.id
               AND closed.to_state IN ('completed', 'abandoned')
              WHERE work.task_id = ",
            $task,
            ")"
        )
    };
}

/// Whether the requester's answer was settled since the ticket's work closed:
/// a reply written or posted, one the operator dropped, or one Swarm could not
/// write.
macro_rules! ticket_answered_since {
    ($task:literal) => {
        concat!(
            "(EXISTS (SELECT 1 FROM jira_reply_drafts answer WHERE answer.task_id = ",
            $task,
            " AND answer.drafted_at >= ",
            crate::ticket_work::ticket_work_closed_at!($task),
            ") OR EXISTS (SELECT 1 FROM task_activity said WHERE said.task_id = ",
            $task,
            " AND said.occurred_at >= ",
            crate::ticket_work::ticket_work_closed_at!($task),
            " AND (said.note LIKE 'Swarm could not write the reply that says this ticket%'
                   OR said.note LIKE 'The operator chose not to post the reply drafted for %')))"
        )
    };
}

/// Whether the ticket's resolution is not the operator's to give yet: its work
/// is not live, or the reply that says it is live is still being written. On a
/// project that resolves by itself nobody is asked at all.
macro_rules! ticket_not_ready {
    ($task:literal) => {
        concat!(
            "(",
            crate::ticket_work::ticket_work_open!($task),
            " OR (",
            crate::ticket_work::ticket_work_closed_at!($task),
            " IS NOT NULL AND ((",
            crate::ticket_work::ticket_work_closed_at!($task),
            " > unixepoch() - ",
            crate::ticket_work::reply_writing_limit!(),
            " AND NOT ",
            crate::ticket_work::ticket_answered_since!($task),
            ") OR EXISTS (SELECT 1 FROM jira_issue_links own
                          JOIN jira_project_bindings asks ON asks.id = own.binding_id
                          WHERE own.task_id = ",
            $task,
            " AND asks.confirm_resolution = 0))))"
        )
    };
}
pub(crate) use {
    reply_writing_limit, ticket_answered_since, ticket_not_ready, ticket_work_closed_at,
};

/// Links the open work of a ticket to the ticket's own task: tasks filed since
/// that name its key or its task, and what its linked tasks were split into.
/// A task that answers a ticket of its own belongs to that one.
pub(crate) fn link(connection: &Connection, task_id: TaskId) -> rusqlite::Result<usize> {
    connection.execute(
        "INSERT INTO task_splits (task_id, piece_task_id, recorded_at)
         SELECT ticket.id, piece.id, unixepoch()
         FROM jira_issue_links link
         JOIN tasks ticket ON ticket.id = link.task_id
         JOIN tasks piece ON piece.hive_id IS ticket.hive_id AND piece.id <> ticket.id
         WHERE link.task_id = ?1 AND piece.removed_at IS NULL
           AND piece.created_at >= ticket.created_at
           AND piece.state NOT IN ('completed', 'abandoned')
           AND NOT EXISTS (SELECT 1 FROM jira_issue_links own WHERE own.task_id = piece.id)
           AND (instr(piece.description, ticket.id) > 0
                OR (' ' || piece.title || ' ' || piece.description || ' ')
                   GLOB '*[^A-Za-z0-9]' || link.issue_key || '[^0-9]*'
                OR EXISTS (SELECT 1 FROM task_splits first
                           JOIN task_splits next ON next.task_id = first.piece_task_id
                           WHERE first.task_id = ticket.id AND next.piece_task_id = piece.id))
         ON CONFLICT(task_id, piece_task_id) DO NOTHING",
        [task_id.to_string()],
    )
}

/// The ticket's work that is not live yet, in the order it was linked.
pub(crate) fn open_work(
    connection: &Connection,
    task_id: TaskId,
) -> Result<Vec<TaskSplitPiece>, TaskStoreError> {
    connection
        .prepare(concat!(
            "SELECT piece.id, piece.title, piece.state
             FROM task_splits work JOIN tasks piece ON piece.id = work.piece_task_id
             WHERE work.task_id = ?1 AND piece.removed_at IS NULL AND ",
            piece_not_live!(),
            " ORDER BY work.recorded_at, piece.id"
        ))?
        .query_map([task_id.to_string()], |row| {
            Ok(TaskSplitPiece {
                task_id: parse_domain_id(&row.get::<_, String>(0)?)?,
                title: row.get(1)?,
                state: parse_domain_id(&row.get::<_, String>(2)?)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(Into::into)
}

/// Refuses to resolve a ticket whose work is not live.
pub(crate) fn ensure_live(
    transaction: &Transaction<'_>,
    task_id: TaskId,
) -> Result<(), TaskStoreError> {
    link(transaction, task_id)?;
    if open_work(transaction, task_id)?.is_empty() {
        Ok(())
    } else {
        Err(TaskStoreError::TicketWorkNotLive)
    }
}

/// Everything the second reply on a ticket is written from, beside the task.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TicketWorkDone {
    /// The last reply written for the ticket, and whether Jira has it.
    pub earlier_reply: Option<(String, bool)>,
    /// The tasks the work went on in.
    pub work: Vec<TaskSplitPiece>,
    /// Whether any of that work is not live yet, as the ticket's card reads it.
    pub open: bool,
}

impl TaskStore {
    /// One pass over the tickets whose resolution is held: links their work,
    /// and lets go of those whose work is live on a project that resolves
    /// tickets by itself. Returns how many it let go.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn follow_ticket_work(&self) -> Result<usize, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let held = transaction
            .prepare(
                "SELECT delivery.task_id FROM jira_transition_deliveries delivery
                 JOIN tasks task ON task.id = delivery.task_id
                 WHERE delivery.state = 'held' AND task.state = 'completed'
                   AND task.removed_at IS NULL",
            )?
            .query_map([], |row| {
                parse_domain_id::<TaskId>(&row.get::<_, String>(0)?)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut linked = 0;
        for task_id in held {
            linked += link(&transaction, task_id)?;
        }
        let released = transaction.execute(
            concat!(
                "UPDATE jira_transition_deliveries
                 SET state = 'queued', available_at = unixepoch(), updated_at = unixepoch()
                 WHERE state = 'held' AND ",
                ticket_work_closed_at!("jira_transition_deliveries.task_id"),
                " IS NOT NULL AND NOT ",
                ticket_work_open!("jira_transition_deliveries.task_id"),
                " AND EXISTS (SELECT 1 FROM jira_issue_links link
                              JOIN jira_project_bindings binding ON binding.id = link.binding_id
                              WHERE link.task_id = jira_transition_deliveries.task_id
                                AND binding.confirm_resolution = 0)"
            ),
            [],
        )?;
        if linked + released > 0 {
            crate::insert_control_room_event(
                &transaction,
                swarm_domain::ControlRoomEventKind::TasksChanged,
            )?;
        }
        transaction.commit()?;
        Ok(released)
    }

    /// Tickets whose work is now live and whose requester has not been told:
    /// a reply drafted before then is about the state before it.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn ticket_replies_to_write(&self) -> Result<Vec<TaskId>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(concat!(
            "SELECT task.id FROM jira_transition_deliveries delivery
             JOIN tasks task ON task.id = delivery.task_id
             JOIN jira_issue_links link ON link.task_id = task.id
             JOIN jira_project_bindings binding ON binding.id = link.binding_id
             WHERE delivery.state = 'held' AND task.state = 'completed'
               AND task.removed_at IS NULL AND binding.confirm_resolution = 1
               AND NOT ",
            ticket_work_open!("task.id"),
            " AND ",
            ticket_work_closed_at!("task.id"),
            " IS NOT NULL AND NOT ",
            ticket_answered_since!("task.id"),
            " AND NOT EXISTS (SELECT 1 FROM jira_reply_drafts draft
                              JOIN jira_comment_deliveries comment ON comment.id = draft.comment_id
                              WHERE draft.task_id = task.id
                                AND comment.state IN ('queued', 'dispatching'))
             ORDER BY delivery.updated_at, task.id"
        ))?;
        statement
            .query_map([], |row| parse_domain_id(&row.get::<_, String>(0)?))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// What was said on the ticket, and the work that went on after it.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn ticket_work_done(&self, task_id: TaskId) -> Result<TicketWorkDone, TaskStoreError> {
        use rusqlite::OptionalExtension as _;
        let connection = self.connection()?;
        let earlier_reply = connection
            .query_row(
                "SELECT draft.body, COALESCE(comment.state = 'delivered', 0)
                 FROM jira_reply_drafts draft
                 LEFT JOIN jira_comment_deliveries comment ON comment.id = draft.comment_id
                 WHERE draft.task_id = ?1 AND COALESCE(comment.staff_only, 0) = 0",
                [task_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let work = connection
            .prepare(
                "SELECT piece.id, piece.title, piece.state
                 FROM task_splits work JOIN tasks piece ON piece.id = work.piece_task_id
                 WHERE work.task_id = ?1 AND piece.removed_at IS NULL
                 ORDER BY work.recorded_at, piece.id",
            )?
            .query_map([task_id.to_string()], |row| {
                Ok(TaskSplitPiece {
                    task_id: parse_domain_id(&row.get::<_, String>(0)?)?,
                    title: row.get(1)?,
                    state: parse_domain_id(&row.get::<_, String>(2)?)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(TicketWorkDone {
            earlier_reply,
            work,
            open: !open_work(&connection, task_id)?.is_empty(),
        })
    }

    /// Records why Swarm could not write the reply, which shows the card.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn note_unwritten_ticket_reply(
        &self,
        task_id: TaskId,
        why: &str,
    ) -> Result<(), TaskStoreError> {
        self.connection()?.execute(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind)
             VALUES (?1, 'noted', ?2, 'system')",
            params![
                task_id.to_string(),
                format!(
                    "Swarm could not write the reply that says this ticket's work is live: {why}."
                )
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "ticket_work_tests.rs"]
mod tests;
