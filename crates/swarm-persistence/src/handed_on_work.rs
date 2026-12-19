//! Where the work of a started task is, once Queen has returned it to its
//! repository's shared work (ADR 0316).
//!
//! Its branch is in the folder of the worker that started it, so the return
//! keeps the remote branches its recorded commits are on, and the brief of the
//! worker that takes it names them.
//!
//! ⚠️ SWARM MOVES NO STARTED WORK BY ITSELF (ADR 0325). It waits for the worker
//! that started it, however long that worker is busy on something else.

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{TaskId, WorkerId};

use crate::TaskStoreError;

/// Adds the table that keeps, beside each return's history line, the branches
/// its work was pushed to.
pub(crate) fn migrate_handed_on_work(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_handed_on_work (
             activity_sequence INTEGER PRIMARY KEY
                 REFERENCES task_activity(sequence) ON DELETE CASCADE,
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             from_worker_id TEXT NOT NULL,
             branches TEXT NOT NULL CHECK (json_valid(branches) AND json_type(branches) = 'array')
         );
         CREATE INDEX IF NOT EXISTS task_handed_on_work_by_task
             ON task_handed_on_work(task_id, activity_sequence);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Where the work of a task handed on from another worker is, for its brief.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HandedOn {
    /// The worker that started it.
    pub from: String,
    /// The remote branches its recorded commits are on, as git names them. Empty
    /// when they are all on the default branch, or when none is recorded.
    pub branches: Vec<String>,
    /// Whether any commit is recorded on it. Work Queen returned may have
    /// none (ADR 0316).
    pub recorded: bool,
}

/// Where the work of a task handed on is, while the worker it went to has yet
/// to start it: the latest line taking it from a worker is a return of
/// started work, by a worker other than `worker_id`, and nobody has started
/// it since.
pub(crate) fn handed_on(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    worker_id: WorkerId,
) -> Result<Option<HandedOn>, TaskStoreError> {
    let found: Option<(String, String, bool)> = transaction
        .query_row(
            "SELECT profile.name, handed.branches,
                    EXISTS (SELECT 1 FROM task_commits c WHERE c.task_id = handed.task_id)
             FROM task_handed_on_work handed
             JOIN worker_profiles profile ON profile.id = handed.from_worker_id
             WHERE handed.task_id = ?1 AND handed.from_worker_id <> ?2
               AND handed.activity_sequence = (SELECT max(entry.sequence) FROM task_activity entry
                   WHERE entry.task_id = ?1 AND entry.kind = 'unassigned')
               AND NOT EXISTS (SELECT 1 FROM task_activity started
                   WHERE started.task_id = ?1 AND started.kind = 'state_changed'
                     AND started.to_state = 'active'
                     AND started.sequence > handed.activity_sequence)",
            params![task_id.to_string(), worker_id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    found
        .map(|(from, branches, recorded)| {
            Ok(HandedOn {
                from,
                branches: serde_json::from_str(&branches).map_err(|error| {
                    TaskStoreError::IntegrityFailure(format!("stored branches: {error}"))
                })?,
                recorded,
            })
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use swarm_domain::{
        CommitRepositoryState, CommitVerdict, ProviderKind, TaskActivityActor, TaskCommit, TaskId,
        TaskState, WorkerSessionId,
    };

    use crate::TaskStore;

    const REPOSITORY: &str = "/projects/petal/.git";
    const DAY: i64 = 86_400;

    fn ready(store: &TaskStore, title: &str) -> TaskId {
        let task = store.create_task(title, "/projects/petal").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        task.id
    }

    /// ADR 0325: started work waits for the worker that started it, with its
    /// commits recorded and a sibling resting, however long that worker is
    /// busy on something else. Work nobody started goes to the sibling.
    #[test]
    fn started_work_waits_for_its_busy_worker_however_long() {
        let store = TaskStore::in_memory().unwrap();
        let queen = TaskActivityActor::worker(store.ensure_queen("/projects/hive").unwrap().id);
        let live = |name: &str, workspace: &str, position: i64| {
            let worker = store
                .create_worker(name, ProviderKind::ClaudeCode, workspace, false, position)
                .unwrap();
            store
                .set_worker_repository(worker.id, Some(REPOSITORY))
                .unwrap();
            let session = WorkerSessionId::new();
            store.bind_worker_session(worker.id, session).unwrap();
            (worker.id, session)
        };
        let (holder, holder_session) = live("Petal", "/projects/petal", 1);
        let (sibling, sibling_session) = live("Petal 2", "/projects/petal-2", 2);

        // Two tasks it started and recorded a commit on: one back from a
        // block, one set aside.
        let started = [(TaskState::Blocked, "a"), (TaskState::Ready, "b")].map(|(leave, sha)| {
            let task = ready(&store, "Started, then waiting");
            store.assign_task_to_worker(task, holder).unwrap();
            store.transition_task(task, TaskState::Active).unwrap();
            store
                .record_task_commits(
                    task,
                    "/projects/petal",
                    CommitRepositoryState::Read,
                    &[TaskCommit {
                        sha: sha.repeat(40),
                        verdict: CommitVerdict::Present,
                        subject: "Half the work".to_owned(),
                        changed_paths: vec!["src/lib.rs".to_owned()],
                        found_in: None,
                        on_default_branch: Some(false),
                    }],
                    1,
                )
                .unwrap();
            store.transition_task(task, leave).unwrap();
            task
        });
        let other = ready(&store, "Something else");
        store.assign_task(other, holder_session).unwrap();
        store.transition_task(other, TaskState::Active).unwrap();
        store.transition_task(started[0], TaskState::Ready).unwrap();
        let untouched = ready(&store, "Nobody started this");
        store
            .route_task_as(untouched, holder, None, &queen)
            .unwrap();

        let now: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap();
        for later in [0, DAY, 7 * DAY] {
            let pass = store
                .settle_shared_work(now + later, &HashSet::from([sibling_session]))
                .unwrap();
            let taken = if later == 0 {
                vec![(untouched, sibling)]
            } else {
                Vec::new()
            };
            assert_eq!(pass.handed_over, taken, "after {later} seconds");
            for task in started {
                let task = store.get_task(task).unwrap();
                assert_eq!(task.state, TaskState::Ready);
                assert_eq!(task.assigned_worker_id, Some(holder));
            }
            // The sibling finishes what it took, and rests again.
            if later == 0 {
                store.transition_task(untouched, TaskState::Active).unwrap();
                store.transition_task(untouched, TaskState::Review).unwrap();
            }
        }
    }
}
