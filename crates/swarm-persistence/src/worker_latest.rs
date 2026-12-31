//! What one worker last said, for the header above its terminal (ADR 0356).
//!
//! Nothing is stored for it: it reads the task history the worker already
//! writes as it works.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use swarm_domain::WorkerId;

use crate::{TaskStore, TaskStoreError};

/// How far back the latest update is looked for, in entries of the whole
/// Hive's history. A worker quieter than this has nothing recent to show, and
/// the bound keeps its read as short as a busy one's.
const LOOK_BACK_ENTRIES: i64 = 50_000;

/// How much of a note is sent: the header shows two lines of it.
const NOTE_CHARS: i64 = 600;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct WorkerUpdate {
    pub at: i64,
    pub note: String,
    pub task_id: String,
    pub task_title: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct WorkerLatest {
    /// The newest note it wrote on any task.
    pub update: Option<WorkerUpdate>,
    /// When its Active task last became Active.
    pub active_since: Option<i64>,
    /// How many of its tasks completed since the moment asked about.
    pub finished: i64,
}

impl TaskStore {
    /// Reads what `worker` last said, and what it finished since `since`.
    ///
    /// # Errors
    /// Returns an error when the history cannot be read.
    pub fn worker_latest(
        &self,
        worker: WorkerId,
        since: i64,
    ) -> Result<WorkerLatest, TaskStoreError> {
        let connection = self.connection()?;
        let worker = worker.to_string();
        let update = connection
            .query_row(
                "SELECT said.occurred_at, substr(said.note, 1, ?3), tasks.id, tasks.title
                 FROM task_activity said JOIN tasks ON tasks.id = said.task_id
                 WHERE said.actor_kind = 'worker' AND said.actor_id = ?1
                   AND trim(COALESCE(said.note, '')) <> ''
                   AND said.sequence > (SELECT COALESCE(MAX(sequence), 0) FROM task_activity) - ?2
                 ORDER BY said.sequence DESC LIMIT 1",
                params![worker, LOOK_BACK_ENTRIES, NOTE_CHARS],
                |row| {
                    Ok(WorkerUpdate {
                        at: row.get(0)?,
                        note: row.get(1)?,
                        task_id: row.get(2)?,
                        task_title: row.get(3)?,
                    })
                },
            )
            .optional()?;
        let active_since = connection.query_row(
            "SELECT MAX(began.occurred_at)
             FROM tasks JOIN task_activity began ON began.task_id = tasks.id
             WHERE tasks.assigned_worker_id = ?1 AND tasks.state = 'active'
               AND began.kind = 'state_changed' AND began.to_state = 'active'",
            [&worker],
            |row| row.get(0),
        )?;
        let finished = connection.query_row(
            "SELECT COUNT(*) FROM tasks
             WHERE assigned_worker_id = ?1 AND state = 'completed' AND updated_at >= ?2
               AND EXISTS (SELECT 1 FROM task_activity done
                           WHERE done.task_id = tasks.id AND done.to_state = 'completed'
                             AND done.occurred_at >= ?2)",
            params![worker, since],
            |row| row.get(0),
        )?;
        Ok(WorkerLatest {
            update,
            active_since,
            finished,
        })
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{ProviderKind, TaskState, WorkerSessionId};

    use super::*;

    fn worker(store: &TaskStore, name: &str) -> (WorkerId, WorkerSessionId) {
        let folder = format!("/projects/{}", name.to_lowercase());
        let worker = store
            .create_worker(name, ProviderKind::ClaudeCode, &folder, false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        (worker.id, session)
    }

    fn started(store: &TaskStore, title: &str, session: WorkerSessionId) -> swarm_domain::TaskId {
        let task = store.create_task(title, "/projects/petal").unwrap().id;
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task(task, session).unwrap();
        store
            .transition_worker_task(task, TaskState::Active, "Started.", session)
            .unwrap();
        task
    }

    #[test]
    fn it_reads_the_workers_own_newest_note_and_when_its_task_started() {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/projects/queen").unwrap();
        let (petal, session) = worker(&store, "Petal");
        let (fern, other) = worker(&store, "Fern");
        let first = started(&store, "Mend the calendar", session);
        store
            .transition_worker_task(first, TaskState::Review, "Tests pass.", session)
            .unwrap();
        let second = started(&store, "Print the seed list", session);
        started(&store, "Another worker's", other);

        let latest = store.worker_latest(petal, 0).unwrap();
        let update = latest.update.unwrap();
        assert_eq!(update.note, "Started.");
        assert_eq!(update.task_id, second.to_string());
        assert_eq!(update.task_title, "Print the seed list");
        assert!(latest.active_since.is_some());
        assert_eq!(
            store
                .worker_latest(fern, 0)
                .unwrap()
                .update
                .unwrap()
                .task_title,
            "Another worker's"
        );
    }

    #[test]
    fn it_counts_only_what_finished_since_the_moment_asked_about() {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/projects/queen").unwrap();
        let (petal, session) = worker(&store, "Petal");
        for title in ["Finished today", "Finished last week"] {
            let task = started(&store, title, session);
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE tasks SET state = 'completed', updated_at = 1000 WHERE id = ?1",
                    [task.to_string()],
                )
                .unwrap();
            store
                .connection()
                .unwrap()
                .execute(
                    "INSERT INTO task_activity (task_id, kind, to_state, actor_kind, occurred_at)
                     VALUES (?1, 'state_changed', 'completed', 'system', ?2)",
                    params![
                        task.to_string(),
                        if title.ends_with("today") { 1000 } else { 10 }
                    ],
                )
                .unwrap();
        }
        // A later correction moves updated_at, and must not count it again.
        assert_eq!(store.worker_latest(petal, 900).unwrap().finished, 1);
        assert_eq!(store.worker_latest(petal, 1).unwrap().finished, 2);
    }

    #[test]
    fn a_worker_that_has_said_nothing_has_no_update() {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/projects/queen").unwrap();
        let (petal, _) = worker(&store, "Petal");
        assert_eq!(
            store.worker_latest(petal, 0).unwrap(),
            WorkerLatest {
                update: None,
                active_since: None,
                finished: 0
            }
        );
    }
}
