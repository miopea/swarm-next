//! A hand-back that waits links what it waits on (ADR 0248).
//!
//! The hand-back, its links and the refusal of a wait named only in prose
//! are one transaction: a refused hand-back writes nothing, and an accepted
//! one never exists without the links it named.

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::{
    HAND_BACK_LINK_REASON, HandBackWaitError, HandBackWaits, NamedTask, TaskActivityActor, TaskId,
    TaskState, task_references,
};

use crate::{TaskMessage, TaskStore, TaskStoreError, parse_domain_id};

impl TaskStore {
    /// Hands reviewed work back to its worker, linking each task in `waits`
    /// as a prerequisite in the same transaction (ADR 0248).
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
        transaction.commit()?;
        Ok(message)
    }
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
        assert_eq!(held.state, TaskState::Review, "the task does not move");
        assert_eq!(
            held.next_move_owner,
            NextMoveOwner::Blocked,
            "held behind the seed, not the worker's"
        );
        assert_eq!(held.prerequisites.len(), 1);
        assert_eq!(held.prerequisites[0].prerequisite_id, seed.id);
        assert_eq!(held.prerequisites[0].reason, HAND_BACK_LINK_REASON);
        let through = held.lane_through.expect("names what it waits on");
        assert_eq!(through.task_id, seed.id);
        assert_eq!(through.title, "Write the af seed");
        let mover = through.moved_by.expect("and who moves it");
        assert_eq!(
            (mover.owner, mover.worker_id, mover.workspace.as_str()),
            (
                store.get_task(seed.id).unwrap().next_move_owner,
                None,
                "/platform"
            ),
            "the seed's own next move, read from its own row"
        );
        assert_eq!(held.lane, None, "a Review has no lane");
        assert_eq!(
            store.task_messages(review).unwrap().len(),
            1,
            "the request still reaches the worker"
        );

        // RECOVERY: the seed finishes, and the move is the worker's again.
        store.transition_task(seed.id, TaskState::Active).unwrap();
        store.transition_task(seed.id, TaskState::Review).unwrap();
        store
            .transition_task(seed.id, TaskState::Completed)
            .unwrap();
        let back = store.get_task(review).unwrap();
        assert_eq!(back.next_move_owner, NextMoveOwner::Worker);
        assert_eq!(back.lane_through, None, "nothing left to wait on");

        // Handed back again, naming the same task already linked: kept.
        store
            .return_review_waiting_on(
                review,
                &request,
                &waits(&[seed.id], &[]),
                &TaskActivityActor::operator(),
                2_000,
                None,
            )
            .unwrap();
        assert_eq!(store.get_task(review).unwrap().prerequisites.len(), 1);
    }

    /// ⚠️ A hand-back behind a task was its worker's again when that task
    /// finished, and nobody told the worker: it sat idle two hours until
    /// Queen asked (ADR 0303). The worker is told once, when the last of the
    /// tasks it waits on finishes, and not before.
    #[test]
    fn a_hand_back_is_told_once_when_the_last_task_it_waits_on_finishes() {
        let store = TaskStore::in_memory().unwrap();
        let review = reviewed(&store, "Preview links in Admin");
        let route = platform(&store, "Preview links route");
        let seed = platform(&store, "Seed the preview keys");
        let request = format!(
            "GO once tasks {} and {} are released; message me then.",
            route.id, seed.id
        );
        let asked = store
            .return_review_waiting_on(
                review,
                &request,
                &waits(&[route.id, seed.id], &[]),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .unwrap();
        let now = || {
            i64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs(),
            )
            .unwrap()
                + 1
        };
        let finish = |task: TaskId| {
            for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
                store.transition_task(task, state).unwrap();
            }
        };
        assert_eq!(store.tell_hand_backs_their_wait_ended(now()).unwrap(), 0);
        finish(route.id);
        assert_eq!(
            store.tell_hand_backs_their_wait_ended(now()).unwrap(),
            0,
            "the seed still holds it"
        );

        finish(seed.id);
        assert_eq!(store.tell_hand_backs_their_wait_ended(now()).unwrap(), 1);
        let messages = store.task_messages(review).unwrap();
        assert_eq!(messages.len(), 2, "the request, then the word");
        let told = &messages[1];
        assert_eq!(told.sender, crate::MessageParty::Swarm);
        assert!(
            told.body.contains("\"Seed the preview keys\" has finished"),
            "{}",
            told.body
        );
        assert!(told.body.contains(&asked.id), "{}", told.body);
        let claimed = store.claim_task_messages(now()).unwrap();
        assert!(
            claimed
                .iter()
                .any(|claim| claim.message.message_id == told.id),
            "the word is claimed for its worker's terminal, not cancelled as a stale release reminder"
        );
        assert_eq!(
            store.tell_hand_backs_their_wait_ended(now()).unwrap(),
            0,
            "told once"
        );
        assert_eq!(
            store.get_task(review).unwrap().state,
            TaskState::Review,
            "it moves nothing"
        );
    }

    /// The word is kept only while the hand-back it is about is owed. Once the
    /// worker takes the review back up, it has nothing to say, and it is
    /// cancelled for that reason, not as a release reminder (ADR 0303).
    #[test]
    fn the_word_that_a_wait_ended_is_dropped_once_its_hand_back_moves_on() {
        let store = TaskStore::in_memory().unwrap();
        let review = reviewed(&store, "Preview links in Admin");
        let route = platform(&store, "Preview links route");
        let request = format!("GO once task {} is released.", route.id);
        store
            .return_review_waiting_on(
                review,
                &request,
                &waits(&[route.id], &[]),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .unwrap();
        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            store.transition_task(route.id, state).unwrap();
        }
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap()
            + 1;
        assert_eq!(store.tell_hand_backs_their_wait_ended(now).unwrap(), 1);
        let told = store.task_messages(review).unwrap().pop().unwrap();
        store.transition_task(review, TaskState::Active).unwrap();

        let claimed = store.claim_task_messages(now).unwrap();
        assert!(
            !claimed
                .iter()
                .any(|claim| claim.message.message_id == told.id)
        );
        let (state, reason): (String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT state, resolution_reason FROM task_message_deliveries WHERE message_id = ?1",
                [&told.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(state, "cancelled");
        assert_eq!(
            reason,
            "the hand-back it was about was answered or moved on before it arrived"
        );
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
