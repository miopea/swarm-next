//! Where a folder's hook keeps a board of what people check, a handoff says
//! what goes on it, and nothing waits on the people who check (ADR 0322).
//!
//! The store reads and keeps an entry from any handoff. Only here is it known
//! whether the task's folder has such a hook, so the asking is here.

use swarm_domain::{StepLeft, Task, TaskState};
use swarm_persistence::{TaskStore, TaskStoreError};

use crate::AppState;

fn refused(why: &str) -> TaskStoreError {
    TaskStoreError::InvalidProofEntry(why.to_owned())
}

/// What an entry is for, after the sentence that says why a move was refused.
fn how_to_write_one() -> String {
    format!(
        "In this folder a person's look goes on the operator's proof board once the work is live, \
         not on a task (ADR 0322). Write it for staff who were not here, in plain words, with no \
         personal details:\n{}",
        swarm_domain::PROOF_ENTRY_FORM
    )
}

/// Whether a handoff still owes its proof entry: not a Check, which closes on
/// its reading, and not a task whose earlier handoff answered.
fn owes_an_entry(store: &TaskStore, task: &Task) -> Result<bool, TaskStoreError> {
    Ok(task.check.is_none() && !store.answers_for_a_look(task.id)?)
}

impl AppState {
    /// Refuses a worker's handoff that says nothing of what a person checks,
    /// and a block or a Check that waits on people checking.
    ///
    /// # Errors
    /// The refusal, with the form that works.
    pub(crate) fn ensure_people_check_on_the_board(
        &self,
        store: &TaskStore,
        task: &Task,
        target: TaskState,
        note: &str,
    ) -> Result<(), TaskStoreError> {
        if !matches!(target, TaskState::Review | TaskState::Blocked)
            || !self.keeps_proof_entries(&task.workspace)
        {
            return Ok(());
        }
        if target == TaskState::Blocked {
            return if swarm_domain::block_waits_on_people_checking(note) {
                Err(refused(&format!(
                    "This waits for people to check finished work, and no task waits for that. \
                     Move it to Review with its proof entry instead. If it built code, record its \
                     production deployment there too, and it closes. {}\n\
                     Only when something cannot go on without their answer, block it with a line \
                     saying what: \"{}\".",
                    how_to_write_one(),
                    swarm_domain::NOT_A_PROOF_ENTRY_FORM
                )))
            } else {
                Ok(())
            };
        }
        // One written wrongly is the store's to refuse, with what is wrong.
        let answered = !matches!(swarm_domain::parse_proof_entry(note), Ok(None));
        // A split task built nothing of its own: its pieces carry theirs.
        let split = !matches!(swarm_domain::parse_split_line(note), Ok(None));
        if !answered && !split && owes_an_entry(store, task)? {
            return Err(refused(&format!(
                "This handoff does not say what a person checks. {}",
                how_to_write_one()
            )));
        }
        if let Ok(Some(check)) = swarm_domain::parse_check_line(note)
            && swarm_domain::step_is_people_checking(&check.what)
        {
            return Err(refused(&format!(
                "This Check line asks for a person's look, which a worker cannot read. Put it in \
                 the proof entry and leave the Check line out. {}",
                how_to_write_one()
            )));
        }
        Ok(())
    }

    /// Refuses a step left after a release that is people checking, where it
    /// would become a task; and a proof entry where no hook would file it.
    ///
    /// # Errors
    /// The refusal, with the form that works.
    pub(crate) fn ensure_looks_are_entries(
        &self,
        workspace: &str,
        steps: &[StepLeft],
    ) -> Result<(), TaskStoreError> {
        let kept = self.keeps_proof_entries(workspace);
        for step in steps {
            match step {
                StepLeft::File { title, text, .. }
                    if kept && swarm_domain::step_is_people_checking(text) =>
                {
                    return Err(refused(&format!(
                        "\"{title}\" is for people to check, so it is the proof entry of this \
                         task and not a task of its own. Leave it out if the handoff's entry \
                         covers it, or write that step as one. {}\n\
                         If it is work after all, add a line to it: \"{}\".",
                        how_to_write_one(),
                        swarm_domain::NOT_A_PROOF_ENTRY_FORM
                    )));
                }
                StepLeft::Look(entry) if !kept => {
                    return Err(refused(&format!(
                        "No hook keeps proof entries for this task's folder, so \"{}\" would \
                         reach nobody. Write the step as a task: what to do, and what shows it \
                         is done.",
                        entry.title
                    )));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// What to tell a worker whose task still owes its proof entry, before it
    /// hands the task in.
    pub(crate) fn proof_entry_owed(&self, store: &TaskStore, task: &Task) -> Option<String> {
        (self.keeps_proof_entries(&task.workspace) && owes_an_entry(store, task).unwrap_or(false))
            .then(|| {
                format!(
                    "When you move it to Review, the note says what a person checks. {}",
                    how_to_write_one()
                )
            })
    }
}
