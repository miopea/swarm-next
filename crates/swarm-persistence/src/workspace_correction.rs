//! Correcting the workspace a task was filed against (ADR 0214).
//!
//! A task's workspace says where its code lives: commit recording reads it,
//! and the release tag check reads the workspace the commits were recorded
//! in. A task filed against the wrong one kept it for its whole life, so its
//! commits were read in a repository that never had them.
//!
//! The change and its reason are written in one transaction with an
//! attributed activity row, so the record says what the workspace was, what it
//! became, why, and who said so. Who may correct it, and which workspaces it
//! may name, are the application's rules; this module stores what it is handed.
//!
//! A task shared with its old repository's workers leaves their shared work in
//! the same transaction, and the next routing pass routes it by the new one
//! (ADR 0201). Kept there, it was handed to a worker of the wrong repository.

use rusqlite::{OptionalExtension as _, params};
use swarm_domain::{ControlRoomEventKind, Task, TaskActivityActor, TaskId};

use crate::{TaskStore, TaskStoreError, insert_control_room_event};

/// What a workspace correction did.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceCorrection {
    /// The workspace changed from `before` to the task's.
    Corrected { before: String, task: Box<Task> },
    /// The task already named that workspace. Nothing was written.
    Unchanged,
    /// The task is finished, so nothing reads its workspace again. Nothing
    /// was written.
    Closed,
}

impl TaskStore {
    /// Points a task at the workspace its work is in, with the reason on the
    /// record.
    ///
    /// # Errors
    /// Returns an error for an empty or oversized workspace or reason, an
    /// unknown or removed task, or unavailable persistence.
    pub fn correct_task_workspace(
        &self,
        task_id: TaskId,
        workspace: &str,
        reason: &str,
        actor: &TaskActivityActor,
    ) -> Result<WorkspaceCorrection, TaskStoreError> {
        let workspace = workspace.trim();
        let reason = reason.trim();
        if workspace.is_empty() || workspace.len() > crate::MAX_WORKSPACE_BYTES {
            return Err(TaskStoreError::InvalidWorkspace);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let current: Option<(String, String, Option<String>)> = transaction
            .query_row(
                "SELECT state, workspace, shared_repository FROM tasks
                 WHERE id = ?1 AND removed_at IS NULL",
                [task_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((state, before, shared)) = current else {
            return Err(TaskStoreError::NotFound);
        };
        if state == "completed" || state == "abandoned" {
            return Ok(WorkspaceCorrection::Closed);
        }
        if before == workspace {
            return Ok(WorkspaceCorrection::Unchanged);
        }
        let left_shared = shared.as_deref().map_or_else(String::new, |shared| {
            format!(
                " It is no longer shared with the workers of {}, and Swarm routes it by its new \
                 workspace.",
                crate::shared_tasks::repository_label(shared)
            )
        });
        let note =
            format!("Workspace corrected from {before} to {workspace}. {reason}{left_shared}");
        if reason.is_empty() || note.len() > crate::MAX_TASK_ACTIVITY_NOTE_BYTES {
            return Err(TaskStoreError::InvalidTaskActivityNote);
        }
        transaction.execute(
            "UPDATE tasks SET workspace = ?2, shared_repository = NULL, updated_at = unixepoch()
             WHERE id = ?1",
            params![task_id.to_string(), workspace],
        )?;
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
             VALUES (?1, 'details_updated', ?2, ?3, ?4)",
            params![
                task_id.to_string(),
                note,
                actor.kind.to_string(),
                actor.id.as_deref()
            ],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        drop(connection);
        Ok(WorkspaceCorrection::Corrected {
            before,
            task: Box::new(self.get_task(task_id)?),
        })
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{TaskActivityActor, TaskActivityKind, TaskState, WorkerId};

    use super::WorkspaceCorrection;
    use crate::{TaskStore, TaskStoreError};

    fn queen() -> TaskActivityActor {
        TaskActivityActor::worker(WorkerId::new())
    }

    #[test]
    fn a_correction_moves_the_workspace_and_says_from_what_and_why() {
        let store = TaskStore::in_memory().unwrap();
        let task = store.create_task("Fix the preset", "/work/cards").unwrap();
        let actor = queen();

        let corrected = store
            .correct_task_workspace(task.id, " /work/tavern ", "The fix is in the fork.", &actor)
            .unwrap();
        let WorkspaceCorrection::Corrected { before, task: now } = corrected else {
            panic!("expected a correction, got {corrected:?}");
        };
        assert_eq!(before, "/work/cards");
        assert_eq!(now.workspace, "/work/tavern");
        assert_eq!(store.get_task(task.id).unwrap().workspace, "/work/tavern");
        // Nothing else about the task moved.
        assert_eq!(now.state, task.state);
        assert_eq!(now.title, task.title);

        let events = store.list_task_activity(task.id, 10).unwrap().events;
        let entry = events.last().unwrap();
        assert_eq!(entry.kind, TaskActivityKind::DetailsUpdated);
        assert_eq!(
            entry.note,
            "Workspace corrected from /work/cards to /work/tavern. The fix is in the fork."
        );
        assert_eq!(entry.actor_id, actor.id);
    }

    #[test]
    fn the_same_workspace_or_a_finished_task_writes_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let task = store.create_task("Fix the preset", "/work/cards").unwrap();
        let written = store.list_task_activity(task.id, 10).unwrap().events.len();

        assert_eq!(
            store
                .correct_task_workspace(task.id, "/work/cards", "Again.", &queen())
                .unwrap(),
            WorkspaceCorrection::Unchanged
        );
        store
            .transition_task(task.id, TaskState::Abandoned)
            .unwrap();
        let written_after_close = store.list_task_activity(task.id, 10).unwrap().events.len();
        assert!(written_after_close > written);
        assert_eq!(
            store
                .correct_task_workspace(task.id, "/work/tavern", "Too late.", &queen())
                .unwrap(),
            WorkspaceCorrection::Closed
        );
        assert_eq!(store.get_task(task.id).unwrap().workspace, "/work/cards");
        assert_eq!(
            store.list_task_activity(task.id, 10).unwrap().events.len(),
            written_after_close
        );
    }

    #[test]
    fn an_empty_workspace_or_reason_and_an_unknown_task_are_refused() {
        let store = TaskStore::in_memory().unwrap();
        let task = store.create_task("Fix the preset", "/work/cards").unwrap();

        assert!(matches!(
            store.correct_task_workspace(task.id, "  ", "Moved.", &queen()),
            Err(TaskStoreError::InvalidWorkspace)
        ));
        assert!(matches!(
            store.correct_task_workspace(task.id, "/work/tavern", " ", &queen()),
            Err(TaskStoreError::InvalidTaskActivityNote)
        ));
        assert!(matches!(
            store.correct_task_workspace(
                task.id,
                "/work/tavern",
                &"x".repeat(crate::MAX_TASK_ACTIVITY_NOTE_BYTES),
                &queen()
            ),
            Err(TaskStoreError::InvalidTaskActivityNote)
        ));
        assert!(matches!(
            store.correct_task_workspace(
                swarm_domain::TaskId::new(),
                "/work/tavern",
                "Moved.",
                &queen()
            ),
            Err(TaskStoreError::NotFound)
        ));
        assert_eq!(store.get_task(task.id).unwrap().workspace, "/work/cards");
    }
}
