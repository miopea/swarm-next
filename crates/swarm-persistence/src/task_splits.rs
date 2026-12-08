//! The tasks a task's work was split into (ADR 0227).
//!
//! A worker hands an umbrella task off to Review with a Split line naming the
//! tasks that carry its work. Swarm checks each is open work on this board,
//! records the links and an empty commit report, and the sweep that settles
//! work which built nothing closes the umbrella citing them. Queen closed
//! umbrellas this way by hand.

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use swarm_domain::{TaskId, TaskState};

use crate::{TaskStore, TaskStoreError};

pub(crate) fn migrate_task_splits(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_splits (
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             piece_task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             recorded_at INTEGER NOT NULL,
             PRIMARY KEY (task_id, piece_task_id),
             CHECK (task_id != piece_task_id)
         );
         CREATE INDEX IF NOT EXISTS task_splits_by_piece ON task_splits(piece_task_id);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

fn refused(why: impl Into<String>) -> TaskStoreError {
    TaskStoreError::InvalidSplit(why.into())
}

/// Reads a Review handoff's Split line and checks each task it names, before
/// anything is written, so a line written wrongly refuses the whole move.
///
/// A split task built nothing itself: work it built goes through its own
/// release, so a task with recorded commits is refused. Each piece carries its
/// own Check, so is a Split line beside a Check line.
pub(crate) fn read_handoff(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    target: TaskState,
    note: &str,
    has_check_line: bool,
    is_check_task: bool,
) -> Result<Option<Vec<TaskId>>, TaskStoreError> {
    if target != TaskState::Review {
        return Ok(None);
    }
    let Some(pieces) =
        swarm_domain::parse_split_line(note).map_err(|error| refused(error.message()))?
    else {
        return Ok(None);
    };
    if is_check_task {
        return Err(refused(
            "A Check task closes on its result, not by a split.",
        ));
    }
    if has_check_line {
        return Err(refused(
            "Each piece carries its own Check: put the Check line on the handoff of the piece \
             it checks, not beside a Split line.",
        ));
    }
    let built: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_commits WHERE task_id = ?1)",
        [task_id.to_string()],
        |row| row.get(0),
    )?;
    if built {
        return Err(refused(
            "This task recorded commits of its own. Hand it off without a Split line, so its \
             work is released and closed on its own, and file what is left as tasks.",
        ));
    }
    for piece in &pieces {
        if *piece == task_id {
            return Err(refused("A task cannot be split into itself."));
        }
        let state: Option<String> = transaction
            .query_row(
                "SELECT piece.state FROM tasks piece JOIN tasks task ON task.id = ?2
                 WHERE piece.id = ?1 AND piece.removed_at IS NULL
                   AND piece.hive_id = task.hive_id",
                params![piece.to_string(), task_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        match state.as_deref() {
            None => return Err(refused(format!("Task {piece} is not on this board."))),
            Some("completed" | "abandoned") => {
                return Err(refused(format!(
                    "Task {piece} is already closed: a Split line names the tasks that carry \
                     the work still to do."
                )));
            }
            Some(_) => {}
        }
    }
    Ok(Some(pieces))
}

/// Records the tasks `task_id` was split into, replacing any earlier split,
/// and an empty commit report: a split task built nothing itself.
pub(crate) fn record(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    pieces: &[TaskId],
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "DELETE FROM task_splits WHERE task_id = ?1",
        [task_id.to_string()],
    )?;
    for piece in pieces {
        transaction.execute(
            "INSERT INTO task_splits (task_id, piece_task_id, recorded_at)
             VALUES (?1, ?2, unixepoch())",
            params![task_id.to_string(), piece.to_string()],
        )?;
    }
    transaction.execute(
        "INSERT INTO task_commit_reports (task_id, workspace, repository_state, reported_at)
         SELECT id, workspace, 'read', unixepoch() FROM tasks WHERE id = ?1
         ON CONFLICT(task_id) DO NOTHING",
        [task_id.to_string()],
    )?;
    Ok(())
}

fn pieces_on(connection: &Connection, task_id: TaskId) -> Result<Vec<TaskId>, TaskStoreError> {
    connection
        .prepare(
            "SELECT piece_task_id FROM task_splits WHERE task_id = ?1
             ORDER BY recorded_at, piece_task_id",
        )?
        .query_map([task_id.to_string()], |row| row.get::<_, String>(0))?
        .map(|piece| {
            piece?
                .parse()
                .map_err(|_| TaskStoreError::IntegrityFailure("split piece id".into()))
        })
        .collect()
}

impl TaskStore {
    /// The tasks `task_id`'s work was split into, in the order its handoff
    /// named them (ADR 0227). Empty when it was not split.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn task_split_pieces(&self, task_id: TaskId) -> Result<Vec<TaskId>, TaskStoreError> {
        let connection = self.connection()?;
        pieces_on(&connection, task_id)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        CommitRepositoryState, CommitVerdict, ProviderKind, TaskCommit, TaskId, TaskState,
        WorkerSessionId,
    };

    use crate::{TaskStore, TaskStoreError};

    /// A store with a worker holding one Active umbrella, and two open pieces.
    fn umbrella() -> (TaskStore, TaskId, TaskId, TaskId) {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Builder", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let task = store.create_task("The export work", "/workspace").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        let first = store.create_task("The export page", "/workspace").unwrap();
        let second = store.create_task("The export email", "/workspace").unwrap();
        store.transition_task(second.id, TaskState::Ready).unwrap();
        (store, task.id, first.id, second.id)
    }

    fn split_rows(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM task_splits", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn a_split_handoff_closes_the_umbrella_with_links_to_its_pieces() {
        let (store, task, first, second) = umbrella();
        store
            .transition_task_with_note(
                task,
                TaskState::Review,
                &format!("The work is filed as two tasks.\nSplit into: {first}, {second}"),
            )
            .unwrap();
        let handed = store.get_task(task).unwrap();
        assert_eq!(
            handed
                .split_into
                .iter()
                .map(|piece| (piece.task_id, piece.title.as_str(), piece.state))
                .collect::<Vec<_>>(),
            [
                (first, "The export page", TaskState::Draft),
                (second, "The export email", TaskState::Ready),
            ]
        );
        assert_eq!(store.task_split_pieces(task).unwrap(), [first, second]);

        let page = store
            .settle_reviewed_work_without_deployment_page(2_000, None)
            .unwrap();
        assert_eq!(page.closed, [task]);
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Completed);
        let note: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1 AND to_state = 'completed'",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            note.contains("split into 2 tasks")
                && note.contains(&first.to_string())
                && note.contains(&second.to_string()),
            "{note}"
        );
        assert!(
            store.get_task(first).unwrap().split_into.is_empty(),
            "only the umbrella links"
        );
    }

    #[test]
    fn a_split_line_that_cannot_carry_the_work_refuses_the_whole_handoff() {
        let (store, task, first, second) = umbrella();
        store.transition_task(second, TaskState::Abandoned).unwrap();
        let nowhere = TaskId::new();
        for (note, says) in [
            (
                format!("Split into: {first}, {nowhere}"),
                "is not on this board",
            ),
            (format!("Split into: {first}, {second}"), "already closed"),
            (format!("Split into: {task}"), "into itself"),
            (
                format!("Split into: {first}, the email"),
                "not a full task id",
            ),
            (
                format!(
                    "Split into: {first}\nCheck: the export count\nAfter: 24 hours from the \
                     production deployment\nPass when: every export lands"
                ),
                "its own Check",
            ),
        ] {
            let refused = store
                .transition_task_with_note(task, TaskState::Review, &note)
                .unwrap_err();
            let TaskStoreError::InvalidSplit(said) = &refused else {
                panic!("{note}: {refused:?}");
            };
            assert!(said.contains(says), "{note}: {said}");
            assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
        }
        assert_eq!(split_rows(&store), 0);

        let commit = TaskCommit {
            sha: "1111111111111111111111111111111111111111".into(),
            verdict: CommitVerdict::Present,
            subject: "feat: the export page".into(),
            changed_paths: vec!["src/export.rs".into()],
            found_in: None,
            on_default_branch: Some(true),
        };
        store
            .record_task_commits(
                task,
                "/workspace",
                CommitRepositoryState::Read,
                &[commit],
                1_000,
            )
            .unwrap();
        let built = store
            .transition_task_with_note(task, TaskState::Review, &format!("Split into: {first}"))
            .unwrap_err();
        assert!(
            matches!(&built, TaskStoreError::InvalidSplit(said) if said.contains("commits of its own")),
            "{built:?}"
        );
        assert_eq!(split_rows(&store), 0);
    }
}
