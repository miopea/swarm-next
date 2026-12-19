//! The operator's answer to what a task waited on them for reaches its worker
//! before the worker's next move of the task (ADR 0327).
//!
//! The answer travels in the brief the task comes back with (ADR 0196), and a
//! brief waits until its worker's terminal rests. A worker in the middle of a
//! turn moved the task first, the move counted the brief as delivered, and the
//! answer was never shown to anyone. On 2026-12-19 the operator told a worker
//! to do a step itself, and two minutes later the worker handed the task off
//! writing that somebody else would do it.

use rusqlite::{OptionalExtension, params};
use swarm_domain::{TaskId, WorkerId};

use crate::{TaskStore, TaskStoreError};

/// The last wait on the operator that was cleared on task `?1`. A later one
/// they cleared with Done has moved the work on, so an older answer is not
/// repeated past it.
pub(crate) const LAST_CLEARED_OPERATOR_WAIT: &str = "(SELECT MAX(cleared.block_sequence)
     FROM task_waits cleared
     WHERE cleared.task_id = ?1 AND cleared.kind = 'operator_action'
       AND cleared.done_at IS NOT NULL)";

/// An answer of the operator's that its task's worker had not been told.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UntoldAnswer {
    /// What the task waited on the operator for.
    pub needs: String,
    /// What they answered, whole.
    pub answer: String,
}

/// Records that `worker` has now been told the operator's last answer on
/// `task`, and returns it. `None` when there is none, or it was told before.
pub(crate) fn tell(
    transaction: &rusqlite::Transaction<'_>,
    task: &str,
    worker: &str,
) -> Result<Option<UntoldAnswer>, TaskStoreError> {
    Ok(transaction
        .query_row(
            &format!(
                "UPDATE task_waits SET answer_told_to = ?2
                 WHERE task_id = ?1 AND answer IS NOT NULL AND answer_told_to IS NOT ?2
                   AND block_sequence = {LAST_CLEARED_OPERATOR_WAIT}
                 RETURNING needs, answer"
            ),
            params![task, worker],
            |row| {
                Ok(UntoldAnswer {
                    needs: row.get(0)?,
                    answer: row.get(1)?,
                })
            },
        )
        .optional()?)
}

impl TaskStore {
    /// Takes the operator's last answer on `task` when `worker` has not been
    /// told it, for the caller to tell it now. It is recorded as told, so it is
    /// returned once.
    ///
    /// # Errors
    /// Propagates persistence failures. Nothing is recorded then.
    pub fn take_untold_answer(
        &self,
        task: TaskId,
        worker: WorkerId,
    ) -> Result<Option<UntoldAnswer>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let untold = tell(&transaction, &task.to_string(), &worker.to_string())?;
        transaction.commit()?;
        Ok(untold)
    }
}

/// Who was told each answer. Nothing recorded it for the answers already
/// there, so each counts as told to the task's worker, unless a brief that
/// would quote it is still waiting to be typed.
pub(crate) fn migrate_untold_answers(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    crate::add_column_once(
        transaction,
        "task_waits",
        "answer_told_to",
        "TEXT CHECK (answer_told_to IS NULL OR answer IS NOT NULL)",
        version,
    )?;
    transaction.execute(
        "UPDATE task_waits SET answer_told_to =
             (SELECT assigned_worker_id FROM tasks WHERE tasks.id = task_waits.task_id)
         WHERE answer IS NOT NULL AND answer_told_to IS NULL
           AND NOT EXISTS (SELECT 1 FROM task_dispatches waiting
               WHERE waiting.task_id = task_waits.task_id AND waiting.state = 'queued')",
        [],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use swarm_domain::{ProviderKind, TaskId, TaskState, WorkerId, WorkerSessionId};

    use super::UntoldAnswer;
    use crate::TaskStore;

    const SIGN_IN: &str = "Sign in to the payments dashboard";
    const DO_IT: &str = "Do it yourself, in a browser.";

    struct Hive {
        store: TaskStore,
        worker: WorkerId,
        task: TaskId,
        now: i64,
    }

    impl Hive {
        fn new() -> Self {
            let store = TaskStore::in_memory().unwrap();
            let worker = worker(&store, "Shop");
            let task = store.create_task("Payments", "/workspace/shop").unwrap().id;
            store.transition_task(task, TaskState::Ready).unwrap();
            store.assign_task_to_worker(task, worker).unwrap();
            store.transition_task(task, TaskState::Active).unwrap();
            let now = store
                .connection()
                .unwrap()
                .query_row("SELECT unixepoch()", [], |row| row.get(0))
                .unwrap();
            Self {
                store,
                worker,
                task,
                now,
            }
        }

        fn wait_on_the_operator(&self, needs: &str) {
            let note = format!("Waiting on: operator\nNeeds: {needs}");
            self.store
                .transition_task_with_note(self.task, TaskState::Blocked, &note)
                .unwrap();
        }

        fn answered(&self) {
            self.wait_on_the_operator(SIGN_IN);
            self.store
                .answer_operator_wait(self.task, DO_IT, self.now)
                .unwrap();
        }

        /// Types the waiting brief, and says whether its arrival was confirmed.
        fn type_the_brief(&self, confirmed: bool) {
            let claims = self
                .store
                .claim_task_dispatches(self.now, &HashSet::new())
                .unwrap();
            assert_eq!(claims.len(), 1, "one brief for the task");
            let (assignment, generation) = (&claims[0].assignment_id, claims[0].generation);
            let kept = if confirmed {
                self.store
                    .complete_task_dispatch(assignment, generation, self.now)
            } else {
                self.store.fail_task_dispatch(
                    assignment,
                    generation,
                    self.now,
                    crate::TaskDispatchFailure::Uncertain,
                )
            };
            assert!(kept.unwrap());
        }

        fn untold(&self, worker: WorkerId) -> Option<UntoldAnswer> {
            self.store.take_untold_answer(self.task, worker).unwrap()
        }
    }

    fn worker(store: &TaskStore, name: &str) -> WorkerId {
        let worker = store
            .create_worker(name, ProviderKind::ClaudeCode, "/workspace/shop", false, 1)
            .unwrap()
            .id;
        store
            .bind_worker_session(worker, WorkerSessionId::new())
            .unwrap();
        worker
    }

    /// The case that raised this: nothing was typed, so the worker is owed the
    /// answer, once.
    #[test]
    fn an_answer_no_brief_carried_is_owed_once() {
        let hive = Hive::new();
        assert_eq!(hive.untold(hive.worker), None, "nothing was answered yet");
        hive.answered();
        assert_eq!(
            hive.untold(hive.worker),
            Some(UntoldAnswer {
                needs: SIGN_IN.to_owned(),
                answer: DO_IT.to_owned(),
            })
        );
        assert_eq!(hive.untold(hive.worker), None);
    }

    /// A typed brief told it. One whose arrival was never confirmed may not
    /// have, so the answer is still owed.
    #[test]
    fn only_a_brief_that_arrived_tells_the_answer() {
        let hive = Hive::new();
        hive.answered();
        hive.type_the_brief(true);
        assert_eq!(hive.untold(hive.worker), None);

        let hive = Hive::new();
        hive.answered();
        hive.type_the_brief(false);
        assert!(hive.untold(hive.worker).is_some());
    }

    /// A later Done moved the work on, so the older answer is not owed, and a
    /// Done itself has nothing to tell.
    #[test]
    fn a_later_done_leaves_nothing_to_tell() {
        let hive = Hive::new();
        hive.answered();
        hive.wait_on_the_operator("Approve the payments webhook");
        hive.store
            .complete_operator_wait(hive.task, hive.now)
            .unwrap();
        assert_eq!(hive.untold(hive.worker), None);
    }

    /// Being told is one worker's. Whoever takes the task next is owed it too.
    #[test]
    fn the_next_worker_is_told_as_well() {
        let hive = Hive::new();
        hive.answered();
        assert!(hive.untold(hive.worker).is_some());
        let next = worker(&hive.store, "Shop 2");
        assert!(hive.untold(next).is_some());
        assert_eq!(hive.untold(next), None);
    }

    /// Answers from before this was recorded are not said again, unless the
    /// brief that quotes one is still waiting to be typed.
    #[test]
    fn earlier_answers_count_as_told_unless_their_brief_still_waits() {
        for (typed, owed) in [(true, false), (false, true)] {
            let hive = Hive::new();
            hive.answered();
            if typed {
                hive.type_the_brief(true);
            }
            let mut connection = hive.store.connection().unwrap();
            let transaction = connection.transaction().unwrap();
            transaction
                .execute_batch("ALTER TABLE task_waits DROP COLUMN answer_told_to")
                .unwrap();
            super::migrate_untold_answers(&transaction, crate::CURRENT_SCHEMA_VERSION).unwrap();
            transaction.commit().unwrap();
            drop(connection);
            assert_eq!(hive.untold(hive.worker).is_some(), owed, "typed: {typed}");
        }
    }
}
