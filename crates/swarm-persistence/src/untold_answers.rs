//! The operator's answer to what a task waited for reaches its worker before
//! the worker's next move of the task, once (ADR 0327).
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

/// What the operator answered about the last thing a task waited for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperatorAnswer {
    /// What the task waited for.
    pub needs: String,
    /// What the operator answered, whole.
    pub answer: String,
    /// Who the task waited on when that was not the operator, who answered
    /// for them after three unanswered Rechecks (ADR 0221).
    pub party: Option<String>,
    /// How many images came with it (ADR 0335).
    pub images: usize,
}

/// The last wait on task `?1` that the operator cleared: one on them, or one
/// off the board that went unanswered. Only the last counts. One they cleared
/// with Done has moved the work on, so an older answer is not repeated past it.
const LAST_CLEARED: &str = "SELECT w.block_sequence, w.needs, COALESCE(w.answer, silent.answer),
            w.party, w.answer_told_to,
            (SELECT COUNT(*) FROM task_wait_images image
             WHERE image.task_id = w.task_id AND image.block_sequence = w.block_sequence)
     FROM task_waits w
     LEFT JOIN silent_rechecks silent
       ON silent.task_id = w.task_id AND silent.block_sequence = w.block_sequence
     WHERE w.task_id = ?1
       AND ((w.kind = 'operator_action' AND w.done_at IS NOT NULL) OR silent.done_at IS NOT NULL)
     ORDER BY w.block_sequence DESC LIMIT 1";

/// The operator's last answer on `task` when `worker` has not been told it,
/// and the block it answered. `None` when there is none, or it was told.
fn untold(
    transaction: &rusqlite::Transaction<'_>,
    task: &str,
    worker: &str,
) -> Result<Option<(i64, OperatorAnswer)>, TaskStoreError> {
    let last = transaction
        .query_row(LAST_CLEARED, [task], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, usize>(5)?,
            ))
        })
        .optional()?;
    Ok(
        last.and_then(|(block, needs, answer, party, told_to, images)| {
            let answer = answer.filter(|_| told_to.as_deref() != Some(worker))?;
            Some((
                block,
                OperatorAnswer {
                    needs,
                    answer,
                    party,
                    images,
                },
            ))
        }),
    )
}

/// The answer a brief to `worker` quotes: the operator's last one on `task`,
/// until the worker has been told it.
pub(crate) fn for_brief(
    transaction: &rusqlite::Transaction<'_>,
    task: TaskId,
    worker: WorkerId,
) -> Result<Option<OperatorAnswer>, TaskStoreError> {
    let untold = untold(transaction, &task.to_string(), &worker.to_string())?;
    Ok(untold.map(|(_, answer)| answer))
}

/// Records that `worker` has now been told the operator's last answer on
/// `task`, and returns it. `None` when there is none, or it was told before.
pub(crate) fn tell(
    transaction: &rusqlite::Transaction<'_>,
    task: &str,
    worker: &str,
) -> Result<Option<OperatorAnswer>, TaskStoreError> {
    let Some((block, answer)) = untold(transaction, task, worker)? else {
        return Ok(None);
    };
    transaction.execute(
        "UPDATE task_waits SET answer_told_to = ?3 WHERE task_id = ?1 AND block_sequence = ?2",
        params![task, block, worker],
    )?;
    Ok(Some(answer))
}

impl TaskStore {
    /// Takes the operator's last answer on `task` when `worker` has not been
    /// told it, for the caller to tell it now. It is recorded as told, so it is
    /// returned once and no later brief quotes it.
    ///
    /// # Errors
    /// Propagates persistence failures. Nothing is recorded then.
    pub fn take_untold_answer(
        &self,
        task: TaskId,
        worker: WorkerId,
    ) -> Result<Option<OperatorAnswer>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let untold = tell(&transaction, &task.to_string(), &worker.to_string())?;
        transaction.commit()?;
        Ok(untold)
    }
}

/// Who was told each answer. Nothing recorded it for the answers already
/// there, so each counts as told to the task's worker, unless a brief is still
/// waiting to be typed.
pub(crate) fn migrate_untold_answers(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    crate::add_column_once(transaction, "task_waits", "answer_told_to", "TEXT", version)?;
    transaction.execute(
        "UPDATE task_waits SET answer_told_to =
             (SELECT assigned_worker_id FROM tasks WHERE tasks.id = task_waits.task_id)
         WHERE answer_told_to IS NULL
           AND (answer IS NOT NULL OR EXISTS (SELECT 1 FROM silent_rechecks silent
               WHERE silent.task_id = task_waits.task_id
                 AND silent.block_sequence = task_waits.block_sequence
                 AND silent.answer IS NOT NULL))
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

    use super::OperatorAnswer;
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

        /// Types the waiting brief, whose arrival is confirmed or not, and
        /// returns the answer it quoted.
        fn type_the_brief(&self, confirmed: bool) -> Option<OperatorAnswer> {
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
            claims[0].operator_wait_answer.clone()
        }

        fn untold(&self, worker: WorkerId) -> Option<OperatorAnswer> {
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
            Some(OperatorAnswer {
                needs: SIGN_IN.to_owned(),
                answer: DO_IT.to_owned(),
                party: None,
                images: 0,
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

    /// Told by the refusal of its move, the worker is not told again by the
    /// brief that still waits, or by the one after its next block.
    #[test]
    fn no_later_brief_repeats_an_answer_its_worker_was_told() {
        let hive = Hive::new();
        hive.answered();
        assert!(hive.untold(hive.worker).is_some());
        assert_eq!(hive.type_the_brief(true), None, "the brief that waited");

        let hive = Hive::new();
        hive.answered();
        assert!(hive.type_the_brief(true).is_some());
        let recheck = swarm_domain::format_rfc3339_seconds(hive.now + 2 * 86_400);
        let note = format!("Waiting on: the bank\nNeeds: the account open\nRecheck: {recheck}");
        hive.store
            .transition_task_with_note(hive.task, TaskState::Blocked, &note)
            .unwrap();
        hive.store
            .resume_cleared_waits(hive.now + 3 * 86_400)
            .unwrap();
        assert_eq!(hive.type_the_brief(true), None, "the brief after that wait");
    }

    /// The operator also answers for somebody off the board who never did
    /// (ADR 0221). That answer is kept elsewhere, and is told the same way.
    #[test]
    fn an_answer_for_a_silent_party_is_told_as_well() {
        for by_brief in [true, false] {
            let hive = Hive::new();
            let recheck = swarm_domain::format_rfc3339_seconds(hive.now + 2 * 86_400);
            let note = format!("Waiting on: the bank\nNeeds: the account open\nRecheck: {recheck}");
            hive.store
                .transition_task_with_note(hive.task, TaskState::Blocked, &note)
                .unwrap();
            hive.store
                .connection()
                .unwrap()
                .execute(
                    "INSERT INTO silent_rechecks
                         (task_id, block_sequence, rechecks, waiting_since, raised_at)
                     SELECT task_id, block_sequence, 3, created_at, created_at
                     FROM task_waits WHERE task_id = ?1",
                    [hive.task.to_string()],
                )
                .unwrap();
            hive.store
                .answer_operator_wait(hive.task, DO_IT, hive.now)
                .unwrap();
            let told = if by_brief {
                hive.type_the_brief(true)
            } else {
                hive.untold(hive.worker)
            };
            assert_eq!(
                told,
                Some(OperatorAnswer {
                    needs: "the account open".to_owned(),
                    answer: DO_IT.to_owned(),
                    party: Some("the bank".to_owned()),
                    images: 0,
                })
            );
            assert_eq!(hive.untold(hive.worker), None);
        }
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
