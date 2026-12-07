//! Facts the Tasks board shows beside each open task that the task record
//! does not hold: the repository its workspace is worked in, and when it
//! entered its current state.

use std::collections::HashMap;

use swarm_domain::TaskId;

use crate::ready_routing::home_repository;
use crate::shared_tasks::{SharedRepository, parse_task_id, repository_label};
use crate::{TaskStore, TaskStoreError};

/// What the board shows of each open task beside the task itself.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TaskBoardFacts {
    /// The repository the task's workspace is worked in, by git's common
    /// directory, so one repository's several folders read as one. Absent
    /// where no worker works in that folder.
    pub repositories: HashMap<TaskId, SharedRepository>,
    /// When the task entered the state it is in, Unix seconds.
    pub state_entered_at: HashMap<TaskId, i64>,
}

impl TaskStore {
    /// The board facts of every open task.
    ///
    /// The time a task entered its state is the last activity that moved it
    /// there: its creation for a draft, or a state change. A correction
    /// records the state too, but moves nothing, so it does not count.
    ///
    /// # Errors
    /// Returns an error when storage is unavailable.
    pub fn task_board_facts(&self) -> Result<TaskBoardFacts, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(concat!(
            "SELECT t.id, ",
            home_repository!("t.workspace"),
            ", (SELECT max(entry.occurred_at) FROM task_activity entry
                WHERE entry.task_id = t.id AND entry.to_state = t.state
                  AND entry.kind IN ('created', 'state_changed'))
             FROM tasks t
             WHERE t.removed_at IS NULL AND t.state NOT IN ('completed', 'abandoned')"
        ))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut facts = TaskBoardFacts::default();
        for (task_id, repository, entered) in rows {
            let task_id = parse_task_id(&task_id)?;
            if let Some(repository) = repository {
                facts.repositories.insert(
                    task_id,
                    SharedRepository {
                        label: repository_label(&repository),
                        repository,
                    },
                );
            }
            if let Some(entered) = entered {
                facts.state_entered_at.insert(task_id, entered);
            }
        }
        Ok(facts)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{ProviderKind, TaskActivityActor, TaskState};

    use crate::TaskStore;

    /// One repository's two folders read as one, a folder no worker works in
    /// has no repository, and the time in a state counts from the last move
    /// into it, not from a correction made while it was there.
    #[test]
    fn the_board_reads_each_task_s_repository_and_when_it_entered_its_state() {
        let store = TaskStore::in_memory().unwrap();
        let first = store
            .create_worker(
                "Platform",
                ProviderKind::ClaudeCode,
                "/work/platform",
                false,
                1,
            )
            .unwrap();
        let second = store
            .create_worker(
                "Platform 2",
                ProviderKind::ClaudeCode,
                "/work/platform-2",
                false,
                2,
            )
            .unwrap();
        for worker in [first.id, second.id] {
            store
                .set_worker_repository(worker, Some("/work/platform/.git"))
                .unwrap();
        }
        let in_first = store.create_task("One", "/work/platform").unwrap();
        let in_second = store.create_task("Two", "/work/platform-2").unwrap();
        let nowhere = store.create_task("Three", "/elsewhere").unwrap();
        let backdate = |task: swarm_domain::TaskId, kind: &str, at: i64| {
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE task_activity SET occurred_at = ?3 WHERE task_id = ?1 AND kind = ?2",
                    rusqlite::params![task.to_string(), kind, at],
                )
                .unwrap();
        };
        backdate(in_first.id, "created", 100);
        store
            .transition_task(in_second.id, TaskState::Ready)
            .unwrap();
        backdate(in_second.id, "state_changed", 200);
        store
            .append_task_correction(
                in_second.id,
                "A later note on the same Ready task.",
                &TaskActivityActor::operator(),
            )
            .unwrap();
        backdate(in_second.id, "corrected", 900);

        let facts = store.task_board_facts().unwrap();
        let labels: Vec<_> = [in_first.id, in_second.id]
            .iter()
            .map(|id| facts.repositories[id].label.clone())
            .collect();
        assert_eq!(labels, ["platform", "platform"]);
        assert_eq!(
            facts.repositories[&in_first.id].repository,
            facts.repositories[&in_second.id].repository
        );
        assert!(!facts.repositories.contains_key(&nowhere.id));
        assert_eq!(facts.state_entered_at[&in_first.id], 100);
        assert_eq!(
            facts.state_entered_at[&in_second.id], 200,
            "a correction is not a move"
        );
    }
}
