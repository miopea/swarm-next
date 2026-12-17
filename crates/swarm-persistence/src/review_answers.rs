//! Exact request correlation for worker answers, independent of delivery.
use crate::{MessageEnd, TaskMessage, TaskStore, TaskStoreError, insert_control_room_event};
use rusqlite::{OptionalExtension, params};
use swarm_domain::{ControlRoomEventKind, TaskId, WorkerId};

/// One current review marker, including whether its reply identity is usable.
#[derive(serde::Serialize)]
pub struct ReturnedReviewRequest {
    pub request_message_id: Option<String>,
    pub request_worker_id: Option<String>,
    pub answer_message_id: Option<String>,
    pub status: &'static str,
}

/// Whether Queen has asked this worker, as the managed Scout, for a second
/// opinion on this task: a message from her to it there has been delivered.
/// With a reply id, that message must be the one being answered.
///
/// This is the answering half of the one cross-worker exception Queen's send
/// admits (ADR 0028). Without it Scout could be asked and had no way to reply.
fn second_opinion_asked(
    tx: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    worker_id: WorkerId,
    reply_to: Option<&str>,
) -> Result<bool, TaskStoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_messages m
         JOIN worker_profiles scout ON scout.id = m.recipient_worker_id
         WHERE m.task_id = ?1 AND m.sender = 'queen' AND m.recipient = 'worker'
           AND m.recipient_worker_id = ?2 AND m.delivered_at IS NOT NULL
           AND scout.system_role = 'scout' AND scout.archived_at IS NULL
           AND (?3 IS NULL OR m.id = ?3))",
        params![task_id.to_string(), worker_id.to_string(), reply_to],
        |row| row.get(0),
    )?)
}

/// Whether a `reply_to` naming something other than the open request goes as
/// an ordinary message (ADR 0299). It must name one of Queen's messages to
/// this worker on this task, and no returned-review request may be open for
/// the worker there. With one open, the worker may have meant it and named the
/// wrong message, so the refusal stands.
fn names_no_open_request(
    tx: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    worker_id: WorkerId,
    reply_to: &str,
) -> Result<bool, TaskStoreError> {
    Ok(tx.query_row(
        concat!(
            "SELECT EXISTS(SELECT 1 FROM task_messages m
             WHERE m.id = ?3 AND m.task_id = ?1 AND m.sender = 'queen'
               AND m.recipient = 'worker' AND m.recipient_worker_id = ?2)
         AND NOT EXISTS(SELECT 1 FROM task_returned_reviews r
             JOIN tasks t ON t.id = r.task_id
             WHERE r.task_id = ?1 AND t.state = 'review'
               AND r.answered_at IS NULL AND r.request_message_id IS NOT NULL
               AND r.request_worker_id = ?2
               AND NOT ",
            crate::task_waits::returned_review_replaced!("r"),
            ")"
        ),
        params![task_id.to_string(), worker_id.to_string(), reply_to],
        |row| row.get(0),
    )?)
}

/// Fence automatic no-deployment settlement against an unanswered current request.
pub(super) fn ensure_no_pending_request(
    tx: &rusqlite::Transaction<'_>,
    task_id: TaskId,
) -> Result<(), TaskStoreError> {
    let pending: bool = tx.query_row(
        concat!(
            "SELECT EXISTS(SELECT 1 FROM task_returned_reviews r
         JOIN tasks t ON t.id = r.task_id
         WHERE r.task_id = ?1 AND t.state = 'review'
           AND r.answered_at IS NULL AND r.request_message_id IS NOT NULL
           AND r.request_worker_id = t.assigned_worker_id
           AND NOT ",
            crate::task_waits::returned_review_replaced!("r"),
            ")"
        ),
        [task_id.to_string()],
        |row| row.get(0),
    )?;
    if pending {
        return Err(TaskStoreError::ReviewAnswerRequired);
    }
    Ok(())
}

/// Invalidate only an outstanding request; keep its message as historical evidence.
pub(super) fn invalidate_pending_request(
    tx: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    retained_worker: Option<WorkerId>,
) -> rusqlite::Result<()> {
    let changed = tx.execute(
        "UPDATE task_returned_reviews SET request_worker_id = NULL
         WHERE task_id = ?1 AND answered_at IS NULL AND request_message_id IS NOT NULL
           AND (?2 IS NULL OR request_worker_id != ?2)",
        params![
            task_id.to_string(),
            retained_worker.map(|id| id.to_string())
        ],
    )?;
    if changed > 0 {
        crate::message_delivery::cancel_queued_review(tx, task_id)?;
    }
    Ok(())
}

/// Answers a hand-back by the task coming back to Review (ADR 0304): the
/// assignee's owed request is answered now, and the trip back is the answer,
/// so it carries no message of its own. A request owed by anyone else is
/// withdrawn, as leaving Review withdraws one.
pub(super) fn answer_by_returning(
    tx: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    now: i64,
) -> rusqlite::Result<()> {
    let answered: Option<String> = tx
        .query_row(
            "UPDATE task_returned_reviews SET answered_at = ?2
             WHERE task_id = ?1 AND answered_at IS NULL AND request_message_id IS NOT NULL
               AND request_worker_id = (SELECT assigned_worker_id FROM tasks WHERE id = ?1)
             RETURNING request_message_id",
            params![task_id.to_string(), now],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(request) = answered {
        crate::message_delivery::cancel_queued_review(tx, task_id)?;
        crate::review_return_history::record_answer(tx, &request, now)?;
    }
    invalidate_pending_request(tx, task_id, None)
}

/// Brings a task a hand-back moved out of Review back to it, for the
/// worker's reply that answered the hand-back (ADR 0304).
fn bring_back_to_review(
    tx: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    worker_id: WorkerId,
    answer_id: &str,
) -> Result<(), TaskStoreError> {
    TaskStore::transition_in(
        tx,
        task_id,
        swarm_domain::TaskState::Review,
        &format!("Answered Queen's hand-back in message {answer_id}."),
        None,
        &swarm_domain::TaskActivityActor::worker(worker_id),
        false,
        crate::Parking::default(),
        crate::TransitionPath::HandBackAnswer,
    )
}

/// Fixtures that model pre-133 databases must remove these columns as well.
#[cfg(test)]
pub(super) fn remove_schema_for_test(connection: &rusqlite::Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "DROP TABLE task_message_deliveries;
        ALTER TABLE task_returned_reviews DROP COLUMN request_message_id;
        ALTER TABLE task_returned_reviews DROP COLUMN request_worker_id;
        ALTER TABLE task_returned_reviews DROP COLUMN answer_message_id;",
    )
}

pub(super) fn migrate(tx: &rusqlite::Transaction<'_>, version: i64) -> rusqlite::Result<()> {
    if version >= crate::REVIEW_ANSWERS_SCHEMA_VERSION {
        return Ok(());
    }
    for (column, definition) in [
        ("request_message_id", "TEXT REFERENCES task_messages(id)"),
        ("request_worker_id", "TEXT REFERENCES worker_profiles(id)"),
        ("answer_message_id", "TEXT REFERENCES task_messages(id)"),
    ] {
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('task_returned_reviews')
             WHERE name = ?1)",
            [column],
            |row| row.get(0),
        )?;
        if !present {
            tx.execute_batch(&format!(
                "ALTER TABLE task_returned_reviews ADD COLUMN {column} {definition};"
            ))?;
        }
    }
    tx.pragma_update(None, "user_version", crate::REVIEW_ANSWERS_SCHEMA_VERSION)
}

impl TaskStore {
    /// Reads the exact review request without asking a caller to infer it from
    /// message order, timestamps, or matching text.
    ///
    /// # Errors
    /// Returns persistence failures; no marker is distinct from a failed read.
    pub fn returned_review_request(
        &self,
        task_id: TaskId,
    ) -> Result<Option<ReturnedReviewRequest>, TaskStoreError> {
        self.connection()?
            .query_row(
                "SELECT r.request_message_id, r.request_worker_id, r.answer_message_id,
                    r.answered_at, t.state, t.assigned_worker_id
             FROM task_returned_reviews r JOIN tasks t ON t.id = r.task_id
             WHERE r.task_id = ?1 AND t.removed_at IS NULL",
                [task_id.to_string()],
                |row| {
                    let request_message_id: Option<String> = row.get(0)?;
                    let request_worker_id: Option<String> = row.get(1)?;
                    let answer_message_id = row.get(2)?;
                    let answered_at: Option<i64> = row.get(3)?;
                    let state: String = row.get(4)?;
                    let assigned: Option<String> = row.get(5)?;
                    let status = if request_message_id.is_none() {
                        "legacy_unlinked"
                    } else if request_worker_id.is_none()
                        // A hand-back takes its task out of Review and stays
                        // owed until the task comes back (ADR 0304).
                        || !matches!(state.as_str(), "review" | "ready" | "blocked" | "active")
                        || request_worker_id != assigned
                    {
                        "superseded"
                    } else if answered_at.is_some() {
                        "answered"
                    } else {
                        "awaiting_answer"
                    };
                    Ok(ReturnedReviewRequest {
                        request_message_id,
                        request_worker_id,
                        answer_message_id,
                        status,
                    })
                },
            )
            .optional()
            .map_err(TaskStoreError::from)
    }

    /// Saves a scoped worker message and explicitly correlated review answer,
    /// or the managed Scout's answer to a second opinion Queen asked of it.
    ///
    /// A `reply_to` naming one of Queen's other messages to the worker on this
    /// task, while no request is open for it there, goes as an ordinary message
    /// and answers no request (ADR 0299). So does one naming a hand-back whose
    /// task is still Blocked behind other work: the request stays owed until
    /// the task comes back (ADR 0314).
    ///
    /// # Errors
    /// Refuses other workers, a reply identity that is not Queen's message to
    /// this worker, one named while another request is open, a conflicting
    /// answer, invalid text, and persistence failures. No partial answer is
    /// committed.
    pub fn message_queen_from_worker(
        &self,
        task_id: TaskId,
        worker_id: WorkerId,
        body: &str,
        reply_to: Option<&str>,
        now: i64,
    ) -> Result<TaskMessage, TaskStoreError> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let task: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT state, assigned_worker_id FROM tasks WHERE id = ?1 AND removed_at IS NULL",
                [task_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        // A task that does not exist is refused exactly as one that is not
        // yours, so the refusal cannot be used to find out which tasks exist.
        let not_yours = if reply_to.is_some() {
            TaskStoreError::InvalidReviewReply
        } else {
            TaskStoreError::WorkerMessageNotOnOwnTask
        };
        let Some((state, assigned)) = task else {
            return Err(not_yours);
        };
        if assigned.as_deref() != Some(worker_id.to_string().as_str()) {
            // The worker Queen named to release the task may tell her what its
            // release waits on (ADR 0180), and so may the main worker releasing
            // it for a spare one (ADR 0252). Swarm's reminder asks exactly that.
            let releasing = reply_to.is_none()
                && crate::release_waits::releases_in_place_of_assignee(&tx, task_id, worker_id)?;
            if !releasing && !second_opinion_asked(&tx, task_id, worker_id, reply_to)? {
                return Err(not_yours);
            }
            // An answer to a second opinion is a message and nothing more: it
            // moves no review marker, so it cannot answer for the assignee.
            let message = Self::insert_task_message(
                &tx,
                task_id,
                MessageEnd::worker(worker_id),
                MessageEnd::queen(),
                body,
                now,
            )?;
            insert_control_room_event(&tx, ControlRoomEventKind::TasksChanged)?;
            tx.commit()?;
            return Ok(message);
        }
        let mut reply_to = reply_to;
        let mut returning = false;
        if let Some(request_id) = reply_to {
            let marker: Option<(Option<String>, Option<i64>)> = tx
                .query_row(
                    "SELECT answer_message_id, answered_at FROM task_returned_reviews
                 WHERE task_id = ?1 AND request_message_id = ?2 AND request_worker_id = ?3",
                    params![task_id.to_string(), request_id, worker_id.to_string()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            match marker {
                Some((Some(answer_id), _)) => {
                    let sql = format!(
                        "SELECT {} FROM task_messages m WHERE m.id = ?1",
                        crate::messages::MESSAGE_COLUMNS
                    );
                    let saved =
                        tx.query_row(&sql, [answer_id], crate::messages::message_from_row)?;
                    if saved.body != body.trim() {
                        return Err(TaskStoreError::InvalidReviewReply);
                    }
                    return Ok(saved);
                }
                Some((None, None)) if state == "review" => {}
                // A hand-back took its task out of Review (ADR 0304). The reply
                // answers it and brings the task back, below.
                Some((None, None)) if matches!(state.as_str(), "ready" | "active") => {
                    returning = true;
                }
                // Still waiting behind other work: it comes back by itself, so
                // the words go to Queen as they are and answer nothing yet
                // (ADR 0314).
                Some((None, None)) if state == "blocked" => {
                    reply_to = None;
                }
                // A GO, or a request the task has left behind, could only be
                // answered by sending the same words again without the id.
                _ if names_no_open_request(&tx, task_id, worker_id, request_id)? => {
                    reply_to = None;
                }
                _ => return Err(TaskStoreError::InvalidReviewReply),
            }
        }
        if reply_to.is_some() {
            crate::message_delivery::cancel_queued_review(&tx, task_id)?;
        }
        let message = Self::insert_task_message(
            &tx,
            task_id,
            MessageEnd::worker(worker_id),
            MessageEnd::queen(),
            body,
            now,
        )?;
        if let Some(request_id) = reply_to {
            tx.execute(
                "UPDATE task_returned_reviews SET answered_at = ?2, answer_message_id = ?3 WHERE task_id = ?1",
                params![task_id.to_string(), now, message.id],
            )?;
            crate::review_return_history::record_answer(&tx, request_id, now)?;
            if returning {
                bring_back_to_review(&tx, task_id, worker_id, &message.id)?;
            }
        }
        crate::queen_undos::record_report(&tx, task_id, worker_id, body, now)?;
        insert_control_room_event(&tx, ControlRoomEventKind::TasksChanged)?;
        tx.commit()?;
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_domain::{
        NextMoveOwner, ProviderKind, TaskState, WorkerMessagePurpose, WorkerSessionId,
    };

    fn fixture() -> (TaskStore, TaskId, WorkerId, String) {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let task = store.create_task("Review", "/workspace").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.transition_task(task.id, TaskState::Review).unwrap();
        let request = store
            .return_review_to_worker(task.id, "Which SHA?", 100)
            .unwrap();
        (store, task.id, worker.id, request.id)
    }

    #[test]
    fn no_deployment_settlement_waits_for_exact_answer_then_recovers() {
        let (store, task, worker, request) = fixture();
        store
            .record_task_commits(
                task,
                "/workspace",
                swarm_domain::CommitRepositoryState::Read,
                &[],
                101,
            )
            .unwrap();
        assert!(
            store
                .settle_reviewed_work_without_deployment_page(102, None)
                .unwrap()
                .closed
                .is_empty()
        );
        assert_eq!(
            store.completion_evidence(task).unwrap(),
            crate::CompletionEvidence::None
        );
        store
            .message_queen_from_worker(task, worker, "Still checking", None, 103)
            .unwrap();
        assert!(
            store
                .settle_reviewed_work_without_deployment_page(104, None)
                .unwrap()
                .closed
                .is_empty()
        );
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Worker
        );
        store
            .message_queen_from_worker(task, worker, "Nine tests passed", Some(&request), 105)
            .unwrap();
        assert_eq!(
            store
                .settle_reviewed_work_without_deployment_page(106, None)
                .unwrap()
                .closed,
            vec![task]
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Completed);
        assert!(
            store
                .returned_review_request(task)
                .unwrap()
                .unwrap()
                .answer_message_id
                .is_some()
        );
    }

    #[test]
    fn no_deployment_completion_transaction_rechecks_late_review_request() {
        let (store, task, worker, request) = fixture();
        store
            .record_task_commits(
                task,
                "/workspace",
                swarm_domain::CommitRepositoryState::Read,
                &[],
                101,
            )
            .unwrap();
        store
            .message_queen_from_worker(task, worker, "First answer", Some(&request), 102)
            .unwrap();
        // Model a selected candidate whose exemption commits before a new handback.
        store
            .claim_completion_exemption(task, "Nothing built", None, 103)
            .unwrap();
        store
            .approve_completion_exemption(task, "coordinator", "Empty commit report", 103)
            .unwrap();
        let next = store
            .return_review_to_worker(task, "Verify one more condition", 104)
            .unwrap();
        assert!(matches!(
            store.transition_task_guarded(
                task,
                TaskState::Completed,
                "Automatic close",
                None,
                &crate::TaskActivityActor::system(),
                true
            ),
            Err(TaskStoreError::ReviewAnswerRequired)
        ));
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Review);
        assert_eq!(
            store.returned_review_request(task).unwrap().unwrap().status,
            "awaiting_answer"
        );
        store
            .message_queen_from_worker(task, worker, "Verified", Some(&next.id), 105)
            .unwrap();
        assert_eq!(
            store
                .settle_reviewed_work_without_deployment_page(106, None)
                .unwrap()
                .closed,
            vec![task]
        );
    }

    #[test]
    fn only_an_explicit_current_answer_transfers_the_move_and_retries_once() {
        let (store, task, worker, request) = fixture();
        let current = store.returned_review_request(task).unwrap().unwrap();
        assert_eq!(
            current.request_message_id.as_deref(),
            Some(request.as_str())
        );
        assert_eq!(current.status, "awaiting_answer");
        let projected = store.get_task(task).unwrap();
        assert_eq!(
            projected.review_request_id.as_deref(),
            Some(request.as_str())
        );
        assert_eq!(projected.review_request.as_deref(), Some("Which SHA?"));
        store
            .message_queen_from_worker(task, worker, "Checking", None, 101)
            .unwrap();
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Worker
        );
        for id in [&request[..8], "missing"] {
            assert!(
                store
                    .message_queen_from_worker(task, worker, "abc123", Some(id), 102)
                    .is_err()
            );
        }
        assert!(
            store
                .message_queen_from_worker(task, WorkerId::new(), "abc123", Some(&request), 102)
                .is_err()
        );
        let answer = store
            .message_queen_from_worker(task, worker, "abc123", Some(&request), 103)
            .unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Review);
        assert!(store.get_task(task).unwrap().review_request.is_none());
        assert!(store.get_task(task).unwrap().review_request_id.is_none());
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Queen
        );
        let retry = store
            .message_queen_from_worker(task, worker, "abc123", Some(&request), 104)
            .unwrap();
        assert_eq!(answer.id, retry.id);
        let answered = store.returned_review_request(task).unwrap().unwrap();
        assert_eq!(answered.status, "answered");
        assert_eq!(
            answered.answer_message_id.as_deref(),
            Some(answer.id.as_str())
        );
        assert!(
            store
                .message_queen_from_worker(task, worker, "different", Some(&request), 104)
                .is_err()
        );
        assert_eq!(store.task_messages(task).unwrap().len(), 3);
        let next = store
            .return_review_to_worker(task, "Which environment?", 105)
            .unwrap();
        assert_eq!(
            store.get_task(task).unwrap().review_request.as_deref(),
            Some("Which environment?")
        );
        assert!(
            store
                .message_queen_from_worker(task, worker, "abc123", Some(&request), 106)
                .is_err()
        );
        store
            .message_queen_from_worker(task, worker, "development", Some(&next.id), 107)
            .unwrap();
    }

    /// ADR 0297: once the worker answers the newer question Queen asked after
    /// her hand-back, the settle sweep no longer waits on the hand-back.
    #[test]
    fn settlement_does_not_wait_on_a_hand_back_her_newer_question_replaced() {
        let (store, task, worker, request) = fixture();
        let session = WorkerSessionId::new();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .cast_signed();
        store
            .record_task_commits(
                task,
                "/workspace",
                swarm_domain::CommitRepositoryState::Read,
                &[],
                now,
            )
            .unwrap();
        store
            .mark_task_message_delivered(&request, session, now)
            .unwrap();
        let go = store
            .send_queen_worker_message(
                task,
                worker,
                WorkerMessagePurpose::AssignedTask,
                "GO to close it.",
                Some(true),
                now + 1,
            )
            .unwrap();
        store
            .mark_task_message_delivered(&go.id, session, now + 2)
            .unwrap();
        assert!(
            store
                .settle_reviewed_work_without_deployment_page(now + 3, None)
                .unwrap()
                .closed
                .is_empty(),
            "the worker still owes her GO"
        );
        store
            .message_queen_from_worker(task, worker, "Nothing left to do.", None, now + 4)
            .unwrap();
        assert_eq!(
            store
                .settle_reviewed_work_without_deployment_page(now + 5, None)
                .unwrap()
                .closed,
            vec![task]
        );
    }

    /// ADR 0292: only the open request is delivered as one a `reply_to` can
    /// answer. Queen's other messages on the same task are not, and the
    /// request stops being one once it is answered.
    #[test]
    fn only_the_open_returned_review_request_is_delivered_as_answerable() {
        let (store, task, worker, request) = fixture();
        let go = store
            .send_task_message(
                task,
                MessageEnd::queen(),
                MessageEnd::worker(worker),
                "GO for the merge.",
                101,
            )
            .unwrap();
        let answerable = |store: &TaskStore| {
            store
                .pending_task_message_dispatches()
                .unwrap()
                .into_iter()
                .map(|dispatch| (dispatch.message_id, dispatch.open_review_request))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            answerable(&store),
            [(request.clone(), true), (go.id.clone(), false)]
        );
        store
            .message_queen_from_worker(task, worker, "abc123", Some(&request), 102)
            .unwrap();
        assert!(
            answerable(&store)
                .iter()
                .all(|(id, open)| id == &go.id || !open),
            "an answered request is no longer open"
        );
        let merged = store
            .message_queen_from_worker(task, worker, "Merged.", Some(&go.id), 103)
            .expect("ADR 0299: a GO named as reply_to goes as an ordinary message");
        assert_ne!(
            store
                .returned_review_request(task)
                .unwrap()
                .unwrap()
                .answer_message_id
                .as_deref(),
            Some(merged.id.as_str()),
            "the GO is not a request, so naming it answers none"
        );
    }

    /// ADR 0299: a `reply_to` that names no open request goes as an ordinary
    /// message. These are the two refusals a Check of ADR 0292 found: a
    /// hand-back named after its worker had moved the task out of Review, and
    /// a GO named on a task never handed back. While a hand-back is open,
    /// naming another message stays refused: the worker may have meant it.
    ///
    /// ABLATION: refuse every `reply_to` that is not the open request and the
    /// two late answers fail; drop the open-request condition and the first
    /// assertion fails.
    #[test]
    fn a_reply_to_that_names_no_open_request_goes_as_an_ordinary_message() {
        let (store, task, worker, request) = fixture();
        let go = store
            .send_queen_worker_message(
                task,
                worker,
                WorkerMessagePurpose::AssignedTask,
                "GO to merge.",
                Some(true),
                101,
            )
            .unwrap();
        assert!(
            matches!(
                store.message_queen_from_worker(task, worker, "Merged.", Some(&go.id), 102),
                Err(TaskStoreError::InvalidReviewReply)
            ),
            "with the hand-back open, the worker may have meant it"
        );

        // The worker moves the task on, which supersedes the hand-back.
        store.transition_task(task, TaskState::Active).unwrap();
        store.transition_task(task, TaskState::Blocked).unwrap();
        let late = store
            .message_queen_from_worker(task, worker, "Blocked.", Some(&request), 103)
            .unwrap();
        store
            .message_queen_from_worker(task, worker, "Merged.", Some(&go.id), 104)
            .unwrap();
        let marker = store.returned_review_request(task).unwrap().unwrap();
        assert_eq!(marker.status, "superseded");
        assert_eq!(marker.answer_message_id, None);
        assert_eq!(
            store
                .task_messages(task)
                .unwrap()
                .into_iter()
                .map(|message| message.body)
                .collect::<Vec<_>>(),
            ["Which SHA?", "GO to merge.", "Blocked.", "Merged."]
        );
        assert!(
            matches!(
                store.message_queen_from_worker(task, worker, "Mine.", Some(&late.id), 105),
                Err(TaskStoreError::InvalidReviewReply)
            ),
            "only one of Queen's messages to this worker can be named"
        );

        let never_returned = store.create_task("Merge", "/workspace").unwrap();
        store
            .transition_task(never_returned.id, TaskState::Ready)
            .unwrap();
        store
            .assign_task_to_worker(never_returned.id, worker)
            .unwrap();
        store
            .transition_task(never_returned.id, TaskState::Active)
            .unwrap();
        store
            .transition_task(never_returned.id, TaskState::Review)
            .unwrap();
        let go = store
            .send_queen_worker_message(
                never_returned.id,
                worker,
                WorkerMessagePurpose::AssignedTask,
                "GO to merge.",
                Some(true),
                110,
            )
            .unwrap();
        store
            .message_queen_from_worker(never_returned.id, worker, "Merged.", Some(&go.id), 111)
            .unwrap();
        assert!(
            store
                .returned_review_request(never_returned.id)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn answer_event_failure_rolls_back_message_and_ownership() {
        let (store, task, worker, request) = fixture();
        store
            .connection()
            .unwrap()
            .execute_batch(
                "CREATE TEMP TRIGGER reject_answer_event BEFORE INSERT ON control_room_events
             BEGIN SELECT RAISE(ABORT, 'injected event failure'); END;",
            )
            .unwrap();
        assert!(
            store
                .message_queen_from_worker(task, worker, "abc123", Some(&request), 101)
                .is_err()
        );
        assert_eq!(store.task_messages(task).unwrap().len(), 1);
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Worker
        );
        store
            .connection()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_answer_event")
            .unwrap();
        store
            .message_queen_from_worker(task, worker, "abc123", Some(&request), 102)
            .unwrap();
        assert_eq!(store.task_messages(task).unwrap().len(), 2);
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Queen
        );
    }

    #[test]
    fn reassignment_does_not_transfer_the_old_workers_reply_authority() {
        let (store, task, worker, request) = fixture();
        let other = store
            .create_worker(
                "Clover",
                ProviderKind::ClaudeCode,
                "/workspace/other",
                false,
                2,
            )
            .unwrap();
        store.assign_task_to_worker(task, other.id).unwrap();
        assert!(store.get_task(task).unwrap().review_request.is_none());
        assert!(store.get_task(task).unwrap().review_request_id.is_none());
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Queen
        );
        assert_eq!(
            store.returned_review_request(task).unwrap().unwrap().status,
            "superseded"
        );
        for sender in [worker, other.id] {
            assert!(
                store
                    .message_queen_from_worker(task, sender, "abc123", Some(&request), 101)
                    .is_err()
            );
        }
        assert!(
            store
                .message_queen_from_worker(task, worker, "Old worker", None, 101)
                .is_err()
        );
        store.assign_task_to_worker(task, worker).unwrap();
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Queen
        );
        // ADR 0299: back on the task, the worker's answer naming the old
        // request goes as an ordinary message and does not revive it.
        store
            .message_queen_from_worker(task, worker, "old answer", Some(&request), 102)
            .unwrap();
        assert_eq!(
            store.returned_review_request(task).unwrap().unwrap().status,
            "superseded"
        );
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Queen
        );
        assert_eq!(store.task_messages(task).unwrap().len(), 2);
    }

    #[test]
    fn reopened_or_unassigned_work_cannot_resurrect_an_old_request() {
        for reopen in [false, true] {
            let (store, task, worker, request) = fixture();
            // Rebinding the same worker alone preserves their current question.
            store.assign_task_to_worker(task, worker).unwrap();
            assert_eq!(
                store.returned_review_request(task).unwrap().unwrap().status,
                "awaiting_answer"
            );
            if reopen {
                store.transition_task(task, TaskState::Active).unwrap();
                store.transition_task(task, TaskState::Review).unwrap();
            } else {
                store.unassign_task(task).unwrap();
                store.assign_task_to_worker(task, worker).unwrap();
            }
            assert_eq!(
                store.get_task(task).unwrap().next_move_owner,
                NextMoveOwner::Queen
            );
            assert_eq!(
                store.returned_review_request(task).unwrap().unwrap().status,
                "superseded"
            );
            store
                .message_queen_from_worker(task, worker, "old answer", Some(&request), 101)
                .unwrap();
            assert_eq!(
                store.returned_review_request(task).unwrap().unwrap().status,
                "superseded",
                "an ordinary message does not resurrect the old request"
            );
            let next = store
                .return_review_to_worker(task, "Which SHA now?", 102)
                .unwrap();
            store
                .message_queen_from_worker(task, worker, "new answer", Some(&next.id), 103)
                .unwrap();
        }
    }

    #[test]
    fn migration_leaves_historical_requests_unlinked() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE task_returned_reviews (task_id TEXT PRIMARY KEY,
            request TEXT, returned_at INTEGER, answered_at INTEGER);
            INSERT INTO task_returned_reviews VALUES ('old', 'Which SHA?', 1, NULL);",
            )
            .unwrap();
        let tx = connection.transaction().unwrap();
        migrate(&tx, 132).unwrap();
        tx.commit().unwrap();
        let ids: (Option<String>, Option<String>, Option<String>) = connection.query_row(
            "SELECT request_message_id, request_worker_id, answer_message_id FROM task_returned_reviews",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(ids, (None, None, None));
        assert_eq!(
            connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            133
        );
    }

    #[test]
    fn unlinked_history_does_not_make_the_current_worker_owe_an_answer() {
        let (store, task, worker, request) = fixture();
        store.connection().unwrap().execute(
            "UPDATE task_returned_reviews SET request_message_id = NULL, request_worker_id = NULL WHERE task_id = ?1",
            [task.to_string()],
        ).unwrap();
        assert_eq!(
            store.returned_review_request(task).unwrap().unwrap().status,
            "legacy_unlinked"
        );
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Queen
        );
        store
            .message_queen_from_worker(task, worker, "abc123", Some(&request), 101)
            .unwrap();
        assert_eq!(
            store.returned_review_request(task).unwrap().unwrap().status,
            "legacy_unlinked",
            "an unlinked request is not answered by naming its message"
        );
        assert!(
            store
                .returned_review_request(TaskId::new())
                .unwrap()
                .is_none()
        );
    }

    /// SCOUT CAN ANSWER THE SECOND OPINION QUEEN ASKED OF IT, AND NOTHING WIDER.
    ///
    /// Queen may ask the managed Scout about work it does not own (ADR 0028),
    /// but the answer leg admitted only the assignee. On 2026-10-27 Scout was
    /// asked on an unassigned draft, tried three ways to answer, and was told
    /// each time about review replies. The question was delivered and the
    /// answer had nowhere to go.
    ///
    /// ABLATION: drop the second-opinion admission and Scout's plain answer is
    /// refused; drop its delivered check and the early answer is admitted.
    #[test]
    fn scout_answers_the_second_opinion_it_was_asked_and_no_one_else_can() {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/workspace/queen").unwrap();
        let bystander = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .create_worker(
                "Project Root",
                ProviderKind::ClaudeCode,
                "/projects",
                false,
                2,
            )
            .unwrap();
        let scout = store
            .promote_project_root_to_scout("/projects")
            .unwrap()
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(scout.id, session).unwrap();
        let draft = store.create_task("Someone's draft", "/workspace").unwrap();
        let refused = |sender, body, reply_to| {
            store.message_queen_from_worker(draft.id, sender, body, reply_to, 20)
        };

        assert!(matches!(
            refused(scout.id, "Unasked", None),
            Err(TaskStoreError::WorkerMessageNotOnOwnTask)
        ));
        let asked = store
            .send_queen_worker_message(
                draft.id,
                scout.id,
                WorkerMessagePurpose::ScoutSecondOpinion,
                "Is the builder exported?",
                None,
                10,
            )
            .unwrap();
        assert!(
            matches!(
                refused(scout.id, "Early", None),
                Err(TaskStoreError::WorkerMessageNotOnOwnTask)
            ),
            "a question still waiting to be delivered has not been asked"
        );
        store
            .mark_task_message_delivered(&asked.id, session, 11)
            .unwrap();

        // Both ways Scout tried: with no reply id, and with the question's own.
        store
            .message_queen_from_worker(draft.id, scout.id, "Not exported.", None, 12)
            .unwrap();
        store
            .message_queen_from_worker(draft.id, scout.id, "Rule 6 says ui.", Some(&asked.id), 13)
            .unwrap();
        assert!(matches!(
            refused(scout.id, "Some other id", Some("not-the-question")),
            Err(TaskStoreError::InvalidReviewReply)
        ));
        assert!(matches!(
            refused(bystander.id, "Me too", None),
            Err(TaskStoreError::WorkerMessageNotOnOwnTask)
        ));
        assert!(
            matches!(
                store.message_queen_from_worker(TaskId::new(), scout.id, "Lost", None, 20),
                Err(TaskStoreError::WorkerMessageNotOnOwnTask)
            ),
            "a task that does not exist is refused as one that is not yours"
        );

        let messages = store.task_messages(draft.id).unwrap();
        assert_eq!(
            messages
                .iter()
                .map(|message| message.body.as_str())
                .collect::<Vec<_>>(),
            [
                "Is the builder exported?",
                "Not exported.",
                "Rule 6 says ui."
            ]
        );
        assert!(
            messages[1..]
                .iter()
                .all(|message| message.recipient == crate::MessageParty::Queen),
            "Scout's answers go to Queen and nowhere else"
        );
        assert_eq!(store.get_task(draft.id).unwrap().state, TaskState::Draft);
    }

    /// The rule is Scout's alone: a worker Queen messaged while it owned the
    /// task has no standing on it once the work moves to someone else.
    #[test]
    fn a_former_assignee_is_not_a_second_opinion() {
        let (store, task, worker, request) = fixture();
        store
            .mark_task_message_delivered(&request, WorkerSessionId::new(), 101)
            .unwrap();
        let other = store
            .create_worker("Clover", ProviderKind::ClaudeCode, "/workspace/b", false, 2)
            .unwrap();
        store.assign_task_to_worker(task, other.id).unwrap();
        assert!(matches!(
            store.message_queen_from_worker(task, worker, "Still mine?", None, 102),
            Err(TaskStoreError::WorkerMessageNotOnOwnTask)
        ));
    }
}
