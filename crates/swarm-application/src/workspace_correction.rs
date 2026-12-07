//! Who may correct the workspace a task was filed against, and to what
//! (ADR 0214).
//!
//! Only Queen, because where work belongs is routing. The workspace named must
//! be one a worker is configured on: Ready work nobody holds is routed to its
//! repository's workers (ADR 0201) and its commits are read there, so a path no
//! worker has would route to nobody and read nothing. Who holds the task is not
//! touched: a worker may own work whose code lives elsewhere.

use swarm_domain::{Task, TaskActivityActor, TaskId, WorkerRole};
use swarm_persistence::WorkspaceCorrection;

use crate::{AgentPrincipal, ApplicationError, TaskService, require_queen};

/// The longest reason Queen may give for a correction.
const MAX_WORKSPACE_CORRECTION_REASON_CHARS: usize = 1_000;

impl TaskService {
    /// Points a task at the workspace its work is in. Returns the task and
    /// the workspace it had.
    ///
    /// # Errors
    /// `NotAuthorized` for anyone but Queen. `Refused` for a missing or
    /// overlong reason, a workspace no worker is configured on, the workspace
    /// the task already has, or a finished task.
    pub fn correct_task_workspace(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        workspace: &str,
        reason: &str,
    ) -> Result<(Task, String), ApplicationError> {
        require_queen(principal)?;
        let workspace = workspace.trim();
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().count() > MAX_WORKSPACE_CORRECTION_REASON_CHARS {
            return Err(ApplicationError::Refused(format!(
                "Say why the workspace changes, in at most \
                 {MAX_WORKSPACE_CORRECTION_REASON_CHARS} characters. It goes on the task's record."
            )));
        }
        let configured =
            self.store.list_worker_profiles()?.iter().any(|profile| {
                profile.role == WorkerRole::Worker && profile.workspace == workspace
            });
        if !configured {
            return Err(ApplicationError::Refused(format!(
                "No worker is configured on {workspace}. A task's commits are read in its \
                 workspace and unheld Ready work routes to that workspace's workers, so name \
                 one exactly as swarm_list_workers shows it. Nothing was changed."
            )));
        }
        match self.store.correct_task_workspace(
            task_id,
            workspace,
            reason,
            &TaskActivityActor::worker(principal.worker_id),
        )? {
            WorkspaceCorrection::Corrected { before, task } => Ok((*task, before)),
            WorkspaceCorrection::Unchanged => Err(ApplicationError::Refused(format!(
                "This task already names {workspace}. Nothing was changed."
            ))),
            WorkspaceCorrection::Closed => Err(ApplicationError::Refused(
                "This task is finished, so nothing reads its workspace again. Nothing was \
                 changed."
                    .to_owned(),
            )),
        }
    }
}
