//! Who says how important a task is (ADR 0263).
//!
//! Any worker may propose a due date or who a task affects. Queen confirms it,
//! or sets either herself. The operator does both on the board.

use swarm_domain::{
    ImportanceChange, ProposedImportance, Task, TaskActivityActor, TaskId, TaskState, WorkerRole,
};
use swarm_persistence::TaskStoreError;

use crate::{AgentPrincipal, ApplicationError, TaskService, require_queen};

/// The longest reason a proposal or a correction keeps.
const MAX_REASON_CHARS: usize = 500;

/// Refuses a proposal that names neither fact, or that says nothing about why.
pub(crate) fn ensure_usable(proposal: &ProposedImportance) -> Result<(), ApplicationError> {
    if proposal.due_on.is_none() && proposal.impact.is_none() {
        return Err(ApplicationError::Refused(
            "a proposal names due_on, impact or both, and this one names neither".to_owned(),
        ));
    }
    let reason = proposal.reason.trim();
    if reason.is_empty() || reason.chars().count() > MAX_REASON_CHARS {
        return Err(ApplicationError::Refused(format!(
            "say in 1 to {MAX_REASON_CHARS} characters what shows the date or who is affected"
        )));
    }
    Ok(())
}

impl TaskService {
    /// Corrects a task's priority, due date or impact, which decide its place
    /// in the order (ADR 0262).
    ///
    /// # Errors
    /// Denies a non-Queen caller. Refuses a closed task, a change that names
    /// nothing, and a missing reason.
    pub fn set_task_importance(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        change: ImportanceChange,
        reason: &str,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        require_queen(principal)?;
        self.ensure_still_open(task_id)?;
        if change.is_empty() {
            return Err(ApplicationError::Refused(
                "name the priority, due_on or impact to set, or pass confirm_proposed".to_owned(),
            ));
        }
        let actor = TaskActivityActor::worker(principal.worker_id);
        match self
            .store
            .set_task_importance(task_id, change, &actor, reason, now)
        {
            Ok(()) => self.store.get_task(task_id).map_err(Into::into),
            Err(error @ TaskStoreError::InvalidPlacingReason) => {
                Err(ApplicationError::Refused(error.to_string()))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Takes what was proposed about a task, as it was proposed.
    ///
    /// # Errors
    /// Denies a non-Queen caller, and refuses a closed task and one that
    /// nothing was proposed about.
    pub fn confirm_task_importance(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        require_queen(principal)?;
        self.ensure_still_open(task_id)?;
        let actor = TaskActivityActor::worker(principal.worker_id);
        if !self.store.confirm_task_importance(task_id, &actor, now)? {
            return Err(ApplicationError::Refused(
                "nothing is proposed about this task: set due_on or impact yourself, with what shows it"
                    .to_owned(),
            ));
        }
        self.store.get_task(task_id).map_err(Into::into)
    }

    /// Proposes a due date or an impact on any open task, for Queen or the
    /// operator to confirm. Whether it says anything the task does not.
    ///
    /// Any worker may, on any open task: a proposal decides nothing, and who
    /// learns of a date is seldom who holds the task.
    ///
    /// # Errors
    /// Refuses Queen, who sets them herself, an outside tool, an unusable
    /// proposal, and a task that is not open.
    pub fn propose_task_importance(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        proposal: &ProposedImportance,
        now: i64,
    ) -> Result<bool, ApplicationError> {
        if principal.role != WorkerRole::Worker || self.files_by_intake(principal) {
            return Err(ApplicationError::NotAuthorized);
        }
        ensure_usable(proposal)?;
        self.ensure_still_open(task_id)?;
        let actor = TaskActivityActor::worker(principal.worker_id);
        Ok(self
            .store
            .propose_task_importance(task_id, proposal, &actor, now)?)
    }

    fn ensure_still_open(&self, task_id: TaskId) -> Result<(), ApplicationError> {
        let state = self.store.get_task(task_id)?.state;
        if matches!(state, TaskState::Completed | TaskState::Abandoned) {
            return Err(ApplicationError::Refused(format!(
                "this task is {state}, so how important it is decides nothing"
            )));
        }
        Ok(())
    }
}
