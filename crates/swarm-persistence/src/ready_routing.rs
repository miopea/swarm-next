//! Ready work nobody holds routes itself (ADR 0201).
//!
//! Swarm delivers only work that has a holder or is Shared (ADR 0198). A task
//! made Ready with neither waited for Queen to route it, and her turns wait
//! behind her other deliveries, so Ready work sat for an hour with workers
//! free. Now such a task is routed by the repository its workspace is worked
//! in: Shared where two or more counting workers work there, assigned where
//! exactly one does. Where none does, it stays Queen's, and so does started
//! work in a shared repository, because only one of its folders holds the
//! branch.

use rusqlite::{OptionalExtension, params};
use swarm_domain::{TaskActivityActor, TaskId, WorkerId};

use crate::shared_tasks::{
    SharedTaskMark, parse_task_id, repository_mark, share_within, sharer, untouched,
};
use crate::{TaskStore, TaskStoreError, assign_task_within};

/// Ready tasks one pass routes, each in its own transaction. Every task it
/// routes leaves the set it reads, so the loop ends by itself; this bounds it
/// anyway.
const MAX_ROUTED_PER_PASS: usize = 64;

/// The repository a workspace is worked in: that of a worker whose folder it
/// is, a current worker before an archived one. A folder's path need not be
/// inside its repository's directory, so the path alone cannot say.
macro_rules! home_repository {
    ($workspace:literal) => {
        concat!(
            "(SELECT home.repository FROM worker_profiles home
              WHERE home.workspace = ",
            $workspace,
            " AND home.role = 'worker' AND home.repository IS NOT NULL
              ORDER BY home.archived_at IS NOT NULL, home.created_at DESC, home.id
              LIMIT 1)"
        )
    };
}
pub(crate) use home_repository;

/// What routing a Ready task that nobody held did (ADR 0201).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReadyRouting {
    /// Two or more workers work in its repository, so it is Shared and the
    /// first of them to rest with no better-placed work of its own takes it.
    Shared(SharedTaskMark),
    /// One worker works in its repository, so it is assigned to that worker.
    Assigned { worker_id: WorkerId, worker: String },
    /// No current worker works in its workspace's repository. Queen routes it.
    NoWorker,
    /// It was started before, and its repository has several workers' folders,
    /// so Queen says whose folder holds its branch.
    StartedInSharedRepository { label: String },
}

impl ReadyRouting {
    /// Whether the task now has a holder or is Shared.
    #[must_use]
    pub fn routed(&self) -> bool {
        matches!(self, Self::Shared(_) | Self::Assigned { .. })
    }
}

impl TaskStore {
    /// Routes a Ready task that nobody holds and that is not Shared, by the
    /// repository its workspace is worked in (ADR 0201).
    ///
    /// Returns `None` when there is nothing to route: the task is not Ready,
    /// already has a holder, or is already Shared.
    ///
    /// Ranks the Ready work too, so whether the task heads its queue, and with
    /// it whose move it is, reads the same now as after the next pass
    /// (ADR 0273).
    ///
    /// # Errors
    /// Returns an error when storage is unavailable, and every error assigning
    /// returns.
    pub fn route_ready_task(
        &self,
        id: TaskId,
        now: i64,
    ) -> Result<Option<ReadyRouting>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let routing = route_within(&transaction, id)?;
        if routing.as_ref().is_some_and(ReadyRouting::routed) {
            crate::ready_order::refresh_and_announce(&transaction, now)?;
        }
        transaction.commit()?;
        Ok(routing)
    }

    /// Routes the Ready work nobody holds that a worker can take, in ranked
    /// order (ADR 0262): work in a repository with one worker, and untouched work in a
    /// repository with several. What only Queen can route is not read, so it
    /// is not read again on every pass.
    pub(crate) fn route_unheld_ready_work(
        &self,
    ) -> Result<Vec<(TaskId, ReadyRouting)>, TaskStoreError> {
        let candidates = {
            let connection = self.connection()?;
            let mut statement = connection.prepare(concat!(
                "SELECT id FROM (
                     SELECT t.id, ",
                crate::ready_order::ready_place!("t"),
                " AS place,
                         (SELECT count(*) FROM worker_profiles sharer
                          WHERE sharer.repository = ",
                home_repository!("t.workspace"),
                " AND ",
                sharer!("sharer"),
                ") AS workers,
                         EXISTS (SELECT 1 FROM task_activity started
                             WHERE started.task_id = t.id AND started.kind = 'state_changed'
                               AND started.to_state IN ('active', 'review', 'awaiting_release'))
                           AS started
                     FROM tasks t
                     WHERE t.state = 'ready' AND t.removed_at IS NULL
                       AND t.assigned_worker_id IS NULL AND t.shared_repository IS NULL)
                 WHERE workers = 1 OR (workers >= 2 AND NOT started)
                 ORDER BY place, id
                 LIMIT ?1"
            ))?;
            statement
                .query_map([MAX_ROUTED_PER_PASS], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut routed = Vec::with_capacity(candidates.len());
        for task_id in candidates {
            let id = parse_task_id(&task_id)?;
            let mut connection = self.connection()?;
            let transaction = connection.transaction()?;
            let routing = route_within(&transaction, id)?;
            transaction.commit()?;
            if let Some(routing) = routing
                && routing.routed()
            {
                routed.push((id, routing));
            }
        }
        Ok(routed)
    }
}

pub(crate) fn route_within(
    transaction: &rusqlite::Transaction<'_>,
    id: TaskId,
) -> Result<Option<ReadyRouting>, TaskStoreError> {
    let workspace: Option<String> = transaction
        .query_row(
            "SELECT workspace FROM tasks
             WHERE id = ?1 AND removed_at IS NULL AND state = 'ready'
               AND assigned_worker_id IS NULL AND shared_repository IS NULL",
            [id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    let Some(workspace) = workspace else {
        return Ok(None);
    };
    let repository: Option<String> = transaction.query_row(
        concat!("SELECT ", home_repository!("?1")),
        [&workspace],
        |row| row.get(0),
    )?;
    let Some(repository) = repository else {
        return Ok(Some(ReadyRouting::NoWorker));
    };
    let mark = repository_mark(transaction, &repository)?;
    match mark.workers.as_slice() {
        [] => Ok(Some(ReadyRouting::NoWorker)),
        [only] => {
            let (worker_id, worker) = (only.id, only.name.clone());
            assign_task_within(
                transaction,
                id,
                worker_id,
                &TaskActivityActor::system(),
                &format!(
                    "Routed to {worker}, the only worker of {}: Ready work nobody holds goes to \
                     the workers of its repository (ADR 0201).",
                    mark.label
                ),
            )?;
            Ok(Some(ReadyRouting::Assigned { worker_id, worker }))
        }
        [first, ..] => {
            if !untouched(transaction, id)? {
                return Ok(Some(ReadyRouting::StartedInSharedRepository {
                    label: mark.label,
                }));
            }
            // In the folder it names when that folder is one of the
            // repository's, so routing does not move its workspace.
            let folder: Option<String> = transaction
                .query_row(
                    concat!(
                        "SELECT profile.id FROM worker_profiles profile
                         WHERE profile.workspace = ?1 AND profile.repository = ?2 AND ",
                        sharer!("profile"),
                        " ORDER BY profile.created_at, profile.id LIMIT 1"
                    ),
                    params![workspace, repository],
                    |row| row.get(0),
                )
                .optional()?;
            let folder = match folder {
                Some(id) => crate::shared_tasks::parse_worker_id(&id)?,
                None => first.id,
            };
            share_within(
                transaction,
                id,
                folder,
                &mark,
                &TaskActivityActor::system(),
                "Ready with nobody holding it, so Swarm routed it (ADR 0201). ",
            )?;
            Ok(Some(ReadyRouting::Shared(mark)))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use swarm_domain::{ProviderKind, TaskId, TaskState, WorkerSessionId};

    use super::ReadyRouting;
    use crate::TaskStore;

    const PETAL: &str = "/projects/petal/.git";

    fn worker(
        store: &TaskStore,
        name: &str,
        folder: &str,
        repository: &str,
    ) -> swarm_domain::WorkerProfile {
        let worker = store
            .create_worker(name, ProviderKind::ClaudeCode, folder, false, 1)
            .unwrap();
        store
            .set_worker_repository(worker.id, Some(repository))
            .unwrap();
        worker
    }

    /// Petal has two folders of one repository; Moss has one worker.
    fn hive(store: &TaskStore) -> [swarm_domain::WorkerProfile; 3] {
        store.ensure_queen("/projects/hive").unwrap();
        [
            worker(store, "Petal", "/projects/petal", PETAL),
            worker(store, "Petal 2", "/projects/petal-2", PETAL),
            worker(store, "Moss", "/projects/moss", "/projects/moss/.git"),
        ]
    }

    fn ready(store: &TaskStore, title: &str, workspace: &str) -> TaskId {
        let task = store.create_task(title, workspace).unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        task.id
    }

    fn row(store: &TaskStore, task: TaskId) -> (Option<String>, Option<String>, String) {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT assigned_worker_id, shared_repository, workspace FROM tasks WHERE id = ?1",
                [task.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }

    fn last_line(store: &TaskStore, task: TaskId) -> (String, String) {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT actor_kind, note FROM task_activity WHERE task_id = ?1
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    #[test]
    fn ready_work_in_a_repository_two_workers_share_is_shared_in_its_own_folder() {
        let store = TaskStore::in_memory().unwrap();
        hive(&store);
        let task = ready(&store, "Second folder's work", "/projects/petal-2");

        let routing = store.route_ready_task(task, 1_000).unwrap();

        let Some(ReadyRouting::Shared(mark)) = routing else {
            panic!("expected Shared, got {routing:?}");
        };
        assert_eq!(mark.label, "petal");
        assert_eq!(
            row(&store, task),
            (None, Some(PETAL.to_owned()), "/projects/petal-2".to_owned()),
            "shared, and still in the folder it named"
        );
        let (actor, note) = last_line(&store, task);
        assert_eq!(actor, "system");
        assert!(
            note.starts_with("Ready with nobody holding it, so Swarm routed it (ADR 0201). Shared with the workers of petal: Petal, Petal 2."),
            "{note}"
        );
    }

    #[test]
    fn ready_work_in_a_repository_with_one_worker_is_assigned_to_it() {
        let store = TaskStore::in_memory().unwrap();
        let [_, _, moss] = hive(&store);
        store
            .bind_worker_session(moss.id, WorkerSessionId::new())
            .unwrap();
        let task = ready(&store, "Moss's work", "/projects/moss");

        let routing = store.route_ready_task(task, 1_000).unwrap();

        assert_eq!(
            routing,
            Some(ReadyRouting::Assigned {
                worker_id: moss.id,
                worker: "Moss".to_owned()
            })
        );
        assert_eq!(row(&store, task).0, Some(moss.id.to_string()));
        let briefings: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM task_dispatches WHERE task_id = ?1 AND state = 'queued'",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(briefings, 1, "briefed as on any assignment");
        let (actor, note) = last_line(&store, task);
        assert_eq!(actor, "system");
        assert!(
            note.contains("Routed to Moss, the only worker of moss"),
            "{note}"
        );
    }

    #[test]
    fn ready_work_where_no_worker_works_stays_queens() {
        let store = TaskStore::in_memory().unwrap();
        let [_, _, moss] = hive(&store);
        let nowhere = ready(&store, "Nobody's folder", "/projects/fern");
        store.archive_worker_profile(moss.id).unwrap();
        let orphaned = ready(&store, "An archived worker's folder", "/projects/moss");

        assert_eq!(
            store.route_ready_task(nowhere, 1_000).unwrap(),
            Some(ReadyRouting::NoWorker)
        );
        assert_eq!(
            store.route_ready_task(orphaned, 1_000).unwrap(),
            Some(ReadyRouting::NoWorker)
        );
        for task in [nowhere, orphaned] {
            let (holder, shared, _) = row(&store, task);
            assert_eq!((holder, shared), (None, None));
        }
    }

    #[test]
    fn started_work_in_a_shared_repository_stays_queens() {
        let store = TaskStore::in_memory().unwrap();
        let [petal, ..] = hive(&store);
        let task = store
            .create_task("Started once", "/projects/petal")
            .unwrap();
        store.assign_task_to_worker(task.id, petal.id).unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.transition_task(task.id, TaskState::Blocked).unwrap();
        store.unassign_task(task.id).unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();

        assert_eq!(
            store.route_ready_task(task.id, 1_000).unwrap(),
            Some(ReadyRouting::StartedInSharedRepository {
                label: "petal".to_owned()
            })
        );
        assert_eq!(row(&store, task.id).0, None);
        assert!(
            store
                .settle_shared_work(0, &HashSet::new())
                .unwrap()
                .routed
                .is_empty(),
            "a pass leaves it to Queen"
        );
    }

    #[test]
    fn held_shared_or_unready_work_is_not_routed() {
        let store = TaskStore::in_memory().unwrap();
        let [petal, ..] = hive(&store);
        let held = store.create_task("Held", "/projects/petal").unwrap();
        store.assign_task_to_worker(held.id, petal.id).unwrap();
        store.transition_task(held.id, TaskState::Ready).unwrap();
        let shared = ready(&store, "Shared", "/projects/petal");
        store.route_ready_task(shared, 1_000).unwrap();
        let draft = store.create_task("Draft", "/projects/petal").unwrap();

        for task in [held.id, shared, draft.id] {
            assert_eq!(store.route_ready_task(task, 1_000).unwrap(), None);
        }
        assert_eq!(row(&store, held.id).0, Some(petal.id.to_string()));
    }

    #[test]
    fn a_pass_routes_unheld_ready_work_and_hands_over_what_it_shared() {
        let store = TaskStore::in_memory().unwrap();
        let [petal, _, moss] = hive(&store);
        let session = WorkerSessionId::new();
        store.bind_worker_session(petal.id, session).unwrap();
        let pooled = ready(&store, "Pooled", "/projects/petal");
        let single = ready(&store, "Single", "/projects/moss");
        let nowhere = ready(&store, "Nowhere", "/projects/fern");

        let pass = store
            .settle_shared_work(0, &HashSet::from([session]))
            .unwrap();

        let routed: Vec<TaskId> = pass.routed.iter().map(|(task, _)| *task).collect();
        assert_eq!(
            routed,
            vec![pooled, single],
            "board order, and only what can route"
        );
        assert_eq!(
            pass.handed_over,
            vec![(pooled, petal.id)],
            "shared work is handed over in the same pass"
        );
        assert_eq!(row(&store, single).0, Some(moss.id.to_string()));
        assert_eq!(row(&store, nowhere).0, None);
        assert!(
            store
                .settle_shared_work(0, &HashSet::from([session]))
                .unwrap()
                .routed
                .is_empty(),
            "nothing is routed twice"
        );
    }
}
