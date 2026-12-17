//! A hand-back that waits links what it waits on (ADR 0248), and a hand-back
//! leaves Review (ADR 0304).
//!
//! The hand-back, its links, the refusal of a wait named only in prose and
//! the move out of Review are one transaction: a refused hand-back writes
//! nothing, and an accepted one never exists without the links it named or
//! sits in Review as the worker's move.

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::{
    HAND_BACK_LINK_REASON, HandBackWaitError, HandBackWaits, NamedTask, TaskActivityActor, TaskId,
    TaskState, task_references,
};

use crate::{
    Parking, TaskMessage, TaskStore, TaskStoreError, TransitionPath, parse_domain_id,
    task_waits::{returned_review_owed, unfinished_prerequisite_holds},
};

impl TaskStore {
    /// Hands reviewed work back to its worker, linking each task in `waits`
    /// as a prerequisite in the same transaction (ADR 0248), and moves the
    /// task out of Review: to Blocked behind a linked task that can still
    /// finish, or else to Ready for its worker (ADR 0304).
    ///
    /// The request is read for task ids first. One that can still finish,
    /// is not this task, and that `waits` neither links nor lists as only
    /// mentioned, refuses the whole hand-back, unless it is already a
    /// prerequisite that can still finish.
    ///
    /// # Errors
    /// Refuses an actor other than Queen or the operator, a wait named only
    /// in prose, a link the graph refuses, and every refusal of
    /// [`TaskStore::return_review_to_worker`]. Nothing is written then.
    pub fn return_review_waiting_on(
        &self,
        task_id: TaskId,
        request: &str,
        waits: &HandBackWaits,
        actor: &TaskActivityActor,
        now: i64,
        build: Option<&str>,
    ) -> Result<TaskMessage, TaskStoreError> {
        let request = request.trim();
        if request.is_empty() {
            return Err(TaskStoreError::CompletionEvidenceRequired);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        crate::task_prerequisites::authorize(&transaction, actor)?;
        let state = crate::task_prerequisites::local_task(&transaction, task_id)?;
        refuse_a_wait_in_prose(&transaction, task_id, request, waits)?;
        for &prerequisite in waits.waits_on() {
            crate::task_prerequisites::local_task(&transaction, prerequisite)?;
            if !linked(&transaction, task_id, prerequisite)? {
                crate::task_prerequisites::link_in(
                    &transaction,
                    task_id,
                    state,
                    prerequisite,
                    HAND_BACK_LINK_REASON,
                    actor,
                    now,
                )?;
            }
        }
        let message = Self::return_review_in(&transaction, task_id, request, now, build)?;
        move_out_of_review(&transaction, task_id, &message.id, actor)?;
        transaction.commit()?;
        Ok(message)
    }

    /// Moves out of Review every task there whose hand-back is still owed
    /// (ADR 0304). A hand-back moves its task as it is made, so this finds
    /// the ones handed back before that rule, and any a path misses. Each
    /// moves in its own transaction, read again inside it.
    ///
    /// # Errors
    /// Returns persistence failures. A task that cannot move is left, and
    /// the next pass tries it again.
    pub fn move_hand_backs_out_of_review(&self) -> Result<usize, TaskStoreError> {
        let owed = concat!(
            "SELECT t.id, returned.request_message_id
             FROM tasks t JOIN task_returned_reviews returned ON returned.task_id = t.id
             WHERE t.state = 'review' AND t.removed_at IS NULL AND ",
            returned_review_owed!("t"),
            " ORDER BY t.id"
        );
        let candidates: Vec<(String, String)> = {
            let connection = self.connection()?;
            let mut statement = connection.prepare(owed)?;
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        let mut moved = 0;
        for (task, request) in candidates {
            let task = parse_domain_id::<TaskId>(&task)?;
            let mut connection = self.connection()?;
            let transaction = connection.transaction()?;
            let still_owed: bool = transaction.query_row(
                concat!(
                    "SELECT EXISTS(SELECT 1 FROM tasks t WHERE t.id = ?1 AND t.state = 'review' AND ",
                    returned_review_owed!("t"),
                    ")"
                ),
                [task.to_string()],
                |row| row.get(0),
            )?;
            if !still_owed {
                continue;
            }
            match move_out_of_review(&transaction, task, &request, &TaskActivityActor::system()) {
                Ok(_) => {
                    transaction.commit()?;
                    moved += 1;
                }
                Err(error @ TaskStoreError::Sql(_)) => return Err(error),
                // Refused as a move, such as a shared task's holder rule:
                // it stays, and the next pass tries again.
                Err(_) => {}
            }
        }
        Ok(moved)
    }
}

/// Takes a review Queen has handed back out of Review (ADR 0304): to Blocked
/// while a task it is linked to can still finish, so it comes back by itself
/// when that task does, and otherwise to Ready for its worker. Returns where
/// it went.
pub(crate) fn move_out_of_review(
    transaction: &Transaction<'_>,
    task: TaskId,
    request_message_id: &str,
    actor: &TaskActivityActor,
) -> Result<TaskState, TaskStoreError> {
    let waits: bool = transaction.query_row(
        concat!(
            "SELECT ",
            unfinished_prerequisite_holds!("t"),
            " FROM tasks t WHERE t.id = ?1"
        ),
        [task.to_string()],
        |row| row.get(0),
    )?;
    let (target, note) = if waits {
        (
            TaskState::Blocked,
            format!(
                "Handed back to wait for the tasks it is linked to (ADR 0304). It comes \
                 back by itself when they finish. Queen's request is message \
                 {request_message_id}."
            ),
        )
    } else {
        (
            TaskState::Ready,
            format!(
                "Handed back with work to do (ADR 0304). Queen's request is message \
                 {request_message_id}. Bring it back to Review with what you did."
            ),
        )
    };
    TaskStore::transition_in(
        transaction,
        task,
        target,
        &note,
        None,
        actor,
        false,
        Parking::default(),
        TransitionPath::HandBack,
    )?;
    Ok(target)
}

/// Whether `prerequisite` is linked to `task` already, whatever its reason.
fn linked(
    transaction: &Transaction<'_>,
    task: TaskId,
    prerequisite: TaskId,
) -> Result<bool, TaskStoreError> {
    Ok(transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_prerequisites
         WHERE task_id = ?1 AND prerequisite_id = ?2)",
        params![task.to_string(), prerequisite.to_string()],
        |row| row.get(0),
    )?)
}

/// Refuses a request that names, by id, a task the worker may be waiting on
/// with nothing to say so: a task in this Hive that can still finish, is not
/// `task`, is not accounted for by `waits`, and is not already a prerequisite
/// of `task` that can still finish.
fn refuse_a_wait_in_prose(
    transaction: &Transaction<'_>,
    task: TaskId,
    request: &str,
    waits: &HandBackWaits,
) -> Result<(), TaskStoreError> {
    let mut unlinked = Vec::new();
    for written in task_references(request) {
        let found = tasks_written(transaction, &written)?;
        let [(id, title, state)] = found.as_slice() else {
            if found.len() > 1 {
                return Err(HandBackWaitError::Ambiguous(written).into());
            }
            continue;
        };
        let finished = [TaskState::Completed, TaskState::Abandoned]
            .iter()
            .any(|done| done.to_string() == *state);
        if *id == task
            || finished
            || waits.accounts_for(*id)
            || outstanding(transaction, task, *id)?
        {
            continue;
        }
        unlinked.push(NamedTask {
            written,
            id: *id,
            title: title.clone(),
        });
    }
    if unlinked.is_empty() {
        Ok(())
    } else {
        Err(HandBackWaitError::NamedWithoutLink(unlinked).into())
    }
}

/// This Hive's tasks whose id begins as `written`, with title and state: one,
/// none, or two when it names no task alone.
pub(crate) fn tasks_written(
    connection: &rusqlite::Connection,
    written: &str,
) -> rusqlite::Result<Vec<(TaskId, String, String)>> {
    connection
        .prepare_cached(
            "SELECT id, title, state FROM tasks
             WHERE id GLOB ?1 || '*' AND removed_at IS NULL
               AND hive_id = (SELECT hive_id FROM local_hive_identity WHERE singleton = 1)
             ORDER BY id LIMIT 2",
        )?
        .query_map([written], |row| {
            Ok((
                parse_domain_id::<TaskId>(&row.get::<_, String>(0)?)?,
                row.get(1)?,
                row.get(2)?,
            ))
        })?
        .collect()
}

/// Whether `prerequisite` is a prerequisite of `task` that can still finish.
fn outstanding(
    transaction: &Transaction<'_>,
    task: TaskId,
    prerequisite: TaskId,
) -> Result<bool, TaskStoreError> {
    Ok(transaction
        .query_row(
            "SELECT 1 FROM task_prerequisites p
             JOIN tasks upstream ON upstream.id = p.prerequisite_id
             WHERE p.task_id = ?1 AND p.prerequisite_id = ?2
               AND upstream.removed_at IS NULL
               AND upstream.state NOT IN ('completed', 'abandoned')",
            params![task.to_string(), prerequisite.to_string()],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

#[cfg(test)]
mod tests {
    use std::str::FromStr as _;

    use swarm_domain::{NextMoveOwner, ProviderKind, TaskPrerequisiteError, WorkerSessionId};

    use super::*;

    /// A task in Review, assigned to a worker, and Queen's actor stand-in.
    fn reviewed(store: &TaskStore, title: &str) -> TaskId {
        let task = store.create_task(title, "/member-services").unwrap();
        let worker = store
            .create_worker(
                "Member",
                ProviderKind::ClaudeCode,
                "/member-services",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, session).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.transition_task(task.id, TaskState::Review).unwrap();
        task.id
    }

    fn platform(store: &TaskStore, title: &str) -> swarm_domain::Task {
        let task = store.create_task(title, "/platform").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        task
    }

    fn short(id: TaskId) -> String {
        id.to_string()[..13].to_owned()
    }

    fn waits(on: &[TaskId], mentions: &[TaskId]) -> HandBackWaits {
        HandBackWaits::new(on.to_vec(), mentions.to_vec()).unwrap()
    }

    fn now() -> i64 {
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap()
            + 1
    }

    fn finish(store: &TaskStore, task: TaskId) {
        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            store.transition_task(task, state).unwrap();
        }
    }

    /// A hand-back that waits on a task leaves Review for Blocked, linked to
    /// it, and comes back by itself when it finishes (ADR 0248, ADR 0304).
    #[test]
    fn a_hand_back_that_waits_links_it_and_names_who_moves_it() {
        let store = TaskStore::in_memory().unwrap();
        let review = reviewed(&store, "af Choir page");
        let seed = platform(&store, "Write the af seed");
        let request = format!(
            "After Platform runs the seed on task {}, do the read-back.",
            seed.id
        );
        store
            .return_review_waiting_on(
                review,
                &request,
                &waits(&[seed.id], &[]),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .unwrap();
        let held = store.get_task(review).unwrap();
        assert_eq!(
            held.state,
            TaskState::Blocked,
            "out of Review, behind the seed (ADR 0304)"
        );
        assert_eq!(held.next_move_owner, NextMoveOwner::Blocked);
        assert_eq!(held.prerequisites.len(), 1);
        assert_eq!(held.prerequisites[0].prerequisite_id, seed.id);
        assert_eq!(held.prerequisites[0].reason, HAND_BACK_LINK_REASON);
        let through = held.lane_through.expect("names what it waits on");
        assert_eq!(through.task_id, seed.id);
        assert_eq!(through.title, "Write the af seed");
        assert_eq!(
            store.task_messages(review).unwrap().len(),
            1,
            "the request still reaches the worker"
        );
        assert!(
            store
                .returned_review_request(review)
                .unwrap()
                .is_some_and(|request| request.status == "awaiting_answer"),
            "and stays owed while the task is out of Review"
        );

        // RECOVERY: the seed finishes, and the task comes back by itself.
        assert!(
            store
                .resume_cleared_waits(now())
                .unwrap()
                .resumed
                .is_empty()
        );
        finish(&store, seed.id);
        let resumed = store.resume_cleared_waits(now()).unwrap();
        assert_eq!(resumed.resumed, vec![review]);
        let back = store.get_task(review).unwrap();
        assert_eq!(
            back.state,
            TaskState::Active,
            "started for its worker, who holds nothing else (ADR 0298)"
        );
        assert_eq!(back.next_move_owner, NextMoveOwner::Worker);
    }

    /// A hand-back with work to do leaves Review for Ready, still its
    /// worker's, with its request delivered. The worker answers by replying,
    /// which brings it straight back to Review, or by taking it back up and
    /// moving it to Review. Either way the next move is Queen's (ADR 0304).
    #[test]
    fn a_hand_back_with_work_to_do_goes_to_its_worker_and_comes_back_as_the_answer() {
        let store = TaskStore::in_memory().unwrap();
        let review = reviewed(&store, "Preview links in Admin");
        let worker = store.get_task(review).unwrap().assigned_worker_id.unwrap();
        let hand_back = |request: &str, at: i64| {
            store
                .return_review_waiting_on(
                    review,
                    request,
                    &waits(&[], &[]),
                    &TaskActivityActor::operator(),
                    at,
                    None,
                )
                .unwrap()
        };
        let status = || {
            store
                .returned_review_request(review)
                .unwrap()
                .unwrap()
                .status
        };

        let asked = hand_back("Say which SHA this shipped as.", 1_000);
        let handed = store.get_task(review).unwrap();
        assert_eq!(handed.state, TaskState::Ready, "out of Review (ADR 0304)");
        assert_eq!(handed.next_move_owner, NextMoveOwner::Worker);
        assert_eq!(
            handed.assigned_worker_id,
            Some(worker),
            "still its worker's"
        );
        assert_eq!(status(), "awaiting_answer");
        let claimed = store.claim_task_messages(now()).unwrap();
        assert!(
            claimed
                .iter()
                .any(|claim| claim.message.message_id == asked.id),
            "the request is delivered, not withdrawn by leaving Review"
        );

        // The reply answers it and brings it straight back.
        store
            .message_queen_from_worker(
                review,
                worker,
                "It shipped as abc123.",
                Some(&asked.id),
                now(),
            )
            .unwrap();
        let answered = store.get_task(review).unwrap();
        assert_eq!(answered.state, TaskState::Review);
        assert_eq!(answered.next_move_owner, NextMoveOwner::Queen);
        assert_eq!(status(), "answered");

        // Handed back again, it comes back with the worker's own move too.
        hand_back("Merge main and send me the head.", 2_000);
        assert_eq!(store.get_task(review).unwrap().state, TaskState::Ready);
        store.transition_task(review, TaskState::Active).unwrap();
        store
            .transition_task_with_note(review, TaskState::Review, "Merged; head abc124.")
            .unwrap();
        assert_eq!(
            store.get_task(review).unwrap().next_move_owner,
            NextMoveOwner::Queen
        );
        assert_eq!(status(), "answered", "the trip back is the answer");
        assert_eq!(
            store.move_hand_backs_out_of_review().unwrap(),
            0,
            "and nothing moves it out again"
        );
    }

    /// A hand-back still waiting behind another task is not answered by a
    /// reply: it comes back by itself when that task finishes. The reply's
    /// words still reach Queen, as an ordinary message (ADR 0314).
    ///
    /// ABLATION: refuse the reply again, as ADR 0304 had it, and the send
    /// fails here.
    #[test]
    fn a_reply_to_a_hand_back_still_waiting_goes_as_an_ordinary_message_and_moves_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let review = reviewed(&store, "Proof page v2");
        let worker = store.get_task(review).unwrap().assigned_worker_id.unwrap();
        let seed = platform(&store, "Write the seed");
        let asked = store
            .return_review_waiting_on(
                review,
                &format!("After task {} lands, run the read-back.", seed.id),
                &waits(&[seed.id], &[]),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .unwrap();
        let sent = store
            .message_queen_from_worker(review, worker, "Done already.", Some(&asked.id), now())
            .expect("the reply goes to Queen as an ordinary message");
        assert_eq!(sent.body, "Done already.");
        assert_eq!(sent.recipient, crate::MessageParty::Queen);
        assert_eq!(store.get_task(review).unwrap().state, TaskState::Blocked);
        let request = store.returned_review_request(review).unwrap().unwrap();
        assert_eq!(
            request.request_message_id.as_deref(),
            Some(asked.id.as_str())
        );
        assert_eq!(request.answer_message_id, None, "it answers nothing yet");
        assert_eq!(request.status, "awaiting_answer");
    }

    /// A review handed back before ADR 0304, or by a path that kept it in
    /// Review, is moved out by the coordination pass, once.
    #[test]
    fn the_pass_moves_a_hand_back_still_in_review_out_of_it() {
        let store = TaskStore::in_memory().unwrap();
        let review = reviewed(&store, "Proof page v3");
        store
            .return_review_to_worker(review, "Merge main and send me the head.", 1_000)
            .unwrap();
        assert_eq!(store.get_task(review).unwrap().state, TaskState::Review);
        assert_eq!(store.move_hand_backs_out_of_review().unwrap(), 1);
        let moved = store.get_task(review).unwrap();
        assert_eq!(moved.state, TaskState::Ready);
        assert_eq!(moved.next_move_owner, NextMoveOwner::Worker);
        assert_eq!(store.move_hand_backs_out_of_review().unwrap(), 0, "once");
    }

    #[test]
    fn a_wait_written_only_in_prose_is_refused_and_writes_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let review = reviewed(&store, "Preparing label");
        let seed = platform(&store, "One guarded seed");
        let ingest = platform(&store, "Additive ingest");
        let request = format!(
            "When Platform's seed {} lands, and {} too, send the read-back.",
            short(seed.id),
            ingest.id
        );
        let refused = store
            .return_review_waiting_on(
                review,
                &request,
                &waits(&[], &[]),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .unwrap_err();
        let TaskStoreError::HandBackWait(HandBackWaitError::NamedWithoutLink(named)) = &refused
        else {
            panic!("refused for the prose wait: {refused:?}");
        };
        assert_eq!(
            named.iter().map(|task| task.id).collect::<Vec<_>>(),
            vec![seed.id, ingest.id],
            "both, in the order written"
        );
        assert_eq!(named[0].written, short(seed.id));
        let untouched = store.get_task(review).unwrap();
        assert_eq!(
            untouched.next_move_owner,
            NextMoveOwner::Queen,
            "not handed back"
        );
        assert!(untouched.prerequisites.is_empty(), "and nothing linked");
        assert!(store.task_messages(review).unwrap().is_empty(), "nor sent");

        // Linking one and saying the other is only mentioned is accepted.
        store
            .return_review_waiting_on(
                review,
                &request,
                &waits(&[seed.id], &[ingest.id]),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .unwrap();
        let held = store.get_task(review).unwrap();
        assert_eq!(
            held.prerequisites
                .iter()
                .map(|link| link.prerequisite_id)
                .collect::<Vec<_>>(),
            vec![seed.id],
            "only the wait is linked"
        );
    }

    #[test]
    fn what_a_hand_back_may_name_without_a_link() {
        let store = TaskStore::in_memory().unwrap();
        let review = reviewed(&store, "Donate page");
        let done = platform(&store, "Finished ingest");
        store.transition_task(done.id, TaskState::Active).unwrap();
        store.transition_task(done.id, TaskState::Review).unwrap();
        store
            .transition_task(done.id, TaskState::Completed)
            .unwrap();
        let linked_already = platform(&store, "Linked by Queen earlier");
        store
            .add_task_prerequisite(
                review,
                linked_already.id,
                "Pin rule first",
                &TaskActivityActor::operator(),
                10,
            )
            .unwrap();
        let request = format!(
            "This task {review} waits on {} already. {} is done. Message 0eeeeeee-eeee, \
             commit c0ffee00, and an id of no task here: 0fffffff-ffff.",
            linked_already.id, done.id
        );
        store
            .return_review_waiting_on(
                review,
                &request,
                &waits(&[], &[]),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .expect("itself, finished work, a current link and other records need nothing");
    }

    #[test]
    fn a_short_id_for_two_tasks_and_a_bad_link_refuse_the_whole_hand_back() {
        let store = TaskStore::in_memory().unwrap();
        let review = reviewed(&store, "GUS page");
        let first = platform(&store, "One");
        // A second task whose id starts the same way: same millisecond.
        let twin =
            TaskId::from_str(&format!("{}-ffff-ffff-ffffffffffff", short(first.id))).unwrap();
        let connection = store.connection().unwrap();
        connection
            .execute(
                "CREATE TEMP TABLE twin AS SELECT * FROM tasks WHERE id = ?1",
                [first.id.to_string()],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE twin SET id = ?1, title = 'Twin', position = position + 1000",
                [twin.to_string()],
            )
            .unwrap();
        connection
            .execute("INSERT INTO tasks SELECT * FROM twin", [])
            .unwrap();
        drop(connection);
        let refused = store
            .return_review_waiting_on(
                review,
                &format!("After {} lands.", short(first.id)),
                &waits(&[first.id], &[]),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .unwrap_err();
        assert!(
            matches!(&refused, TaskStoreError::HandBackWait(HandBackWaitError::Ambiguous(written)) if *written == short(first.id)),
            "{refused:?}"
        );

        // A link the graph refuses refuses the hand-back, and nothing stays.
        let refused = store
            .return_review_waiting_on(
                review,
                "Waits on itself.",
                &waits(&[first.id, review], &[]),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .unwrap_err();
        assert!(
            matches!(
                refused,
                TaskStoreError::TaskPrerequisite(TaskPrerequisiteError::SelfReference)
            ),
            "{refused:?}"
        );
        let untouched = store.get_task(review).unwrap();
        assert!(
            untouched.prerequisites.is_empty(),
            "the first link rolled back too"
        );
        assert!(store.task_messages(review).unwrap().is_empty());

        // Only Queen or the operator hands back.
        let worker = store
            .create_worker("Other", ProviderKind::ClaudeCode, "/platform", false, 1)
            .unwrap();
        assert!(matches!(
            store.return_review_waiting_on(
                review,
                "Anything.",
                &waits(&[], &[]),
                &TaskActivityActor::worker(worker.id),
                1_000,
                None,
            ),
            Err(TaskStoreError::TaskPrerequisite(
                TaskPrerequisiteError::Unauthorized
            ))
        ));
    }
}
