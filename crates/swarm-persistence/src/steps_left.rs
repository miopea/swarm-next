//! Released work closes, and each step left is its own task (ADR 0266).
//!
//! Awaiting release means merged and waiting to be released. It also held
//! work already in production that owed something no release brings: a look by
//! a person, a data load, another repository's change. Nothing ended those
//! stays, and Queen wrote the same reason on them again and again.
//!
//! A deployment record may now name what is left. Swarm files each step as a
//! task, links it, and closes the released one, all in the record's own
//! transaction, so no step is lost between the two.
//!
//! WHAT THIS WILL NOT DO: work out what is left. Handoffs say it in prose that
//! mixes it with "Queen's GO, the merge", so the recorder names it, and a
//! released task whose steps nobody named stays open until somebody does.

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::{StepLeft, TaskActivityActor, TaskId, TaskPrerequisite, TaskState, TaskWait};

use crate::task_checks::{clip, note_on, origin, record_state};
use crate::{
    MAX_TASK_DESCRIPTION_BYTES, MAX_TASK_TITLE_BYTES, TaskStore, TaskStoreError, insert_draft,
    proof_entries, ready_routing, task_prerequisites, task_waits,
};

/// Whether a production deployment recorded on the Awaiting release task
/// aliased `$task` is known to carry its merge (ADR 0216), so no release is
/// left to wait for. Git decides, in the release sweep.
macro_rules! production_carries {
    ($task:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM release_waits served
                    WHERE served.task_id = ",
            $task,
            ".id AND served.left_at IS NULL AND served.served_by IS NOT NULL)"
        )
    };
}
pub(crate) use production_carries;

/// What a released task leaves, and who says so.
#[derive(Clone, Copy)]
pub(crate) struct Leaving<'a> {
    pub steps: &'a [StepLeft],
    pub actor: &'a TaskActivityActor,
}

/// Where the released work runs, for the description of what it left.
#[derive(Clone, Copy)]
pub(crate) struct Release<'a> {
    pub environment: &'a str,
    pub reference: &'a str,
}

fn refused(why: impl Into<String>) -> TaskStoreError {
    TaskStoreError::InvalidStepsLeft(why.into())
}

impl TaskStore {
    /// Records the deployment that finished a task's own work, and files what
    /// is left of it as tasks, so the task closes (ADR 0266). Answers the
    /// tasks that carry the steps, in the order they were named.
    ///
    /// # Errors
    /// Refuses a staging record, a step another task cannot carry, and a task
    /// still waiting on one that no step names, plus every refusal an ordinary
    /// record has. Nothing is written when it refuses.
    pub fn record_released_task(
        &self,
        task_id: TaskId,
        environment: &str,
        reference: &str,
        deployed_at: i64,
        steps: &[StepLeft],
        actor: &TaskActivityActor,
    ) -> Result<(crate::TaskDeploymentRecord, Vec<TaskId>), TaskStoreError> {
        self.record_deployment_delivering(
            task_id,
            environment,
            reference,
            deployed_at,
            true,
            Some(Leaving { steps, actor }),
        )
    }

    /// Whether the task waits in Awaiting release, where a record of
    /// production ends the wait or says what is not in it.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn awaits_release(&self, task_id: TaskId) -> Result<bool, TaskStoreError> {
        Ok(self.get_task(task_id)?.state == TaskState::AwaitingRelease)
    }
}

/// The steps a record names, if any. Steps are left once the whole of the
/// task's own work is in production, so a staging record names none.
pub(crate) fn of_whole_work(
    leaving: Option<Leaving<'_>>,
    delivers_whole_task: bool,
) -> Result<Option<Leaving<'_>>, TaskStoreError> {
    let leaving = leaving.filter(|leaving| !leaving.steps.is_empty());
    if leaving.is_some() && !delivers_whole_task {
        return Err(refused(
            "Steps are left once the work is in production, and this record names staging. \
             Record the staging deployment without them, and name them when production runs it.",
        ));
    }
    Ok(leaving)
}

/// Naming what is left is what an earlier partial record of the same
/// deployment was missing: the rest of the task is those steps, so this
/// deployment now delivers all of it.
pub(crate) fn make_whole(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    environment: &str,
    reference: &str,
) -> rusqlite::Result<()> {
    transaction.execute(
        "UPDATE task_deployments SET delivers_whole_task = 1
         WHERE task_id = ?1 AND environment = ?2 AND reference = ?3",
        params![task_id.to_string(), environment, reference],
    )?;
    Ok(())
}

/// Files what `task_id` leaves, links each task that carries a step, and lets
/// go of the prerequisites those steps replace.
pub(crate) fn file(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    leaving: Option<Leaving<'_>>,
    release: Release<'_>,
    now: i64,
) -> Result<Vec<TaskId>, TaskStoreError> {
    let Some(leaving) = leaving else {
        return Ok(Vec::new());
    };
    let mut carriers = Vec::with_capacity(leaving.steps.len());
    for step in leaving.steps {
        let carrier = match step {
            // Nothing to carry: the task's hook files it (ADR 0322).
            StepLeft::Look(entry) => {
                proof_entries::record_step(transaction, task_id, entry, now)?;
                continue;
            }
            StepLeft::CarriedBy(piece) => existing(transaction, task_id, *piece)?,
            StepLeft::File { title, text, wait } => {
                let title = clip(title, MAX_TASK_TITLE_BYTES);
                match filed_before(transaction, task_id, &title)? {
                    Some(filed) => filed,
                    None => new_task(
                        transaction,
                        task_id,
                        &title,
                        text,
                        wait.as_ref(),
                        leaving.actor,
                        release,
                    )?,
                }
            }
        };
        carriers.push(carrier);
    }
    release_prerequisites(transaction, task_id, &carriers, leaving.actor, now)?;
    for carrier in &carriers {
        transaction.execute(
            "INSERT INTO task_splits (task_id, piece_task_id, recorded_at)
             VALUES (?1, ?2, ?3) ON CONFLICT(task_id, piece_task_id) DO NOTHING",
            params![task_id.to_string(), carrier.to_string(), now],
        )?;
    }
    if carriers.is_empty() {
        note_on(
            transaction,
            task_id,
            &format!(
                "Its own work is in {}. What is left is for people to check, as its proof entry \
                 (ADR 0322).",
                release.environment
            ),
        )?;
        return Ok(carriers);
    }
    let named = carriers
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    note_on(
        transaction,
        task_id,
        &format!(
            "Its own work is in {}. What is left goes on in {}: {named} (ADR 0266).",
            release.environment,
            if carriers.len() == 1 {
                "a task of its own"
            } else {
                "tasks of their own"
            }
        ),
    )?;
    Ok(carriers)
}

/// A task that already carries a step: on this board, open, and not this one.
fn existing(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    piece: TaskId,
) -> Result<TaskId, TaskStoreError> {
    if piece == task_id {
        return Err(refused(
            "A released task cannot carry its own step. Write the step out, and Swarm files it.",
        ));
    }
    match task_prerequisites::local_task(transaction, piece) {
        Ok(TaskState::Completed | TaskState::Abandoned) => Err(refused(format!(
            "Task {piece} is closed, so it carries nothing. Leave it out if its step is done, or \
             write out what is still left."
        ))),
        Ok(_) => Ok(piece),
        Err(TaskStoreError::NotFound) => {
            Err(refused(format!("Task {piece} is not on this board.")))
        }
        Err(error) => Err(error),
    }
}

/// The task this one already left under that title, when the same record is
/// sent again.
fn filed_before(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    title: &str,
) -> Result<Option<TaskId>, TaskStoreError> {
    transaction
        .query_row(
            "SELECT piece.id FROM task_splits link JOIN tasks piece ON piece.id = link.piece_task_id
             WHERE link.task_id = ?1 AND piece.title = ?2 AND piece.removed_at IS NULL",
            params![task_id.to_string(), title],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .map(|id| {
            id.parse()
                .map_err(|_| TaskStoreError::IntegrityFailure("step task id".into()))
        })
        .transpose()
}

fn new_task(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    title: &str,
    text: &str,
    wait: Option<&TaskWait>,
    actor: &TaskActivityActor,
    release: Release<'_>,
) -> Result<TaskId, TaskStoreError> {
    let origin = origin(transaction, task_id)?;
    let id = insert_draft(
        transaction,
        origin.hive_id,
        title,
        &clip(
            &format!(
                "{text}\n\nLeft when \"{}\" (task {task_id}) reached {}: {}",
                origin.title, release.environment, release.reference
            ),
            MAX_TASK_DESCRIPTION_BYTES,
        ),
        origin.priority,
        &origin.workspace,
        actor,
    )?;
    // The rest of work due on a date is due on that date. What the work was
    // for does not carry over: a look at a fix is not itself broken.
    transaction.execute(
        "INSERT INTO task_importance (task_id, due_on)
         SELECT ?2, due_on FROM task_importance WHERE task_id = ?1 AND due_on IS NOT NULL",
        params![task_id.to_string(), id.to_string()],
    )?;
    record_state(
        transaction,
        id,
        "draft",
        "ready",
        &format!(
            "Left to do when task {task_id} was released. That work was accepted, so this is \
             ready (ADR 0266)."
        ),
    )?;
    let routing = ready_routing::route_within(transaction, id)?;
    // A wait comes back to whoever does the work. With nobody to come back to,
    // the step stays Ready, where Queen routes it.
    if let Some(wait) = wait
        && routing.is_some_and(|routing| routing.routed())
    {
        record_state(transaction, id, "ready", "blocked", text)?;
        let block = transaction.last_insert_rowid();
        task_waits::record_note_wait(transaction, id, block, Some(wait), actor)?;
    }
    Ok(id)
}

/// Lets go of what the released task waited on. A step that names the task it
/// waited on takes the wait over, and a task that will never finish holds
/// nothing. Anything else would keep released work open with no word on why.
fn release_prerequisites(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    carriers: &[TaskId],
    actor: &TaskActivityActor,
    now: i64,
) -> Result<(), TaskStoreError> {
    for prerequisite in task_prerequisites::read_prerequisites(transaction, task_id)?
        .into_iter()
        .filter(|prerequisite| !prerequisite.satisfied())
    {
        let TaskPrerequisite {
            prerequisite_id, ..
        } = prerequisite;
        let reason = if carriers.contains(&prerequisite_id) {
            "This task's own work is released, and that one carries what is left."
        } else if prerequisite.outstanding() {
            return Err(refused(format!(
                "This task still waits on {prerequisite_id}, \"{}\". Name that task in the steps \
                 left if it carries one of them.",
                prerequisite.title
            )));
        } else {
            "It will not finish, and this task's own work is released."
        };
        transaction.execute(
            "DELETE FROM task_prerequisites WHERE task_id = ?1 AND prerequisite_id = ?2",
            params![task_id.to_string(), prerequisite_id.to_string()],
        )?;
        task_prerequisites::audit(
            transaction,
            task_id,
            prerequisite_id,
            reason,
            "removed",
            actor,
            now,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        CommitRepositoryState, CommitVerdict, NextMoveOwner, ProviderKind, StepLeft,
        TaskActivityActor, TaskCommit, TaskDueDate, TaskId, TaskPriority, TaskState, TaskWaitKind,
        WorkerSessionId, read_steps_left,
    };

    use crate::{TaskStore, TaskStoreError};

    const WORKSPACE: &str = "/projects/petal";
    const NOW: i64 = 2_000_000_000;

    /// A repository with one worker, so a filed step is that worker's.
    fn hive() -> (TaskStore, swarm_domain::WorkerProfile) {
        let store = TaskStore::in_memory().unwrap();
        let worker = petal(&store, "Petal", WORKSPACE);
        (store, worker)
    }

    fn petal(store: &TaskStore, name: &str, folder: &str) -> swarm_domain::WorkerProfile {
        let worker = store
            .create_worker(name, ProviderKind::ClaudeCode, folder, false, 1)
            .unwrap();
        store
            .set_worker_repository(worker.id, Some("/projects/petal/.git"))
            .unwrap();
        worker
    }

    /// Accepted work of `worker` that waits for its release.
    fn parked(store: &TaskStore, worker: &swarm_domain::WorkerProfile, title: &str) -> TaskId {
        let task = in_review(store, worker, title);
        store
            .transition_task(task, TaskState::AwaitingRelease)
            .unwrap();
        task
    }

    fn in_review(store: &TaskStore, worker: &swarm_domain::WorkerProfile, title: &str) -> TaskId {
        if store
            .get_worker_profile(worker.id)
            .unwrap()
            .active_session_id
            .is_none()
        {
            store
                .bind_worker_session(worker.id, WorkerSessionId::new())
                .unwrap();
        }
        let task = store.create_task(title, WORKSPACE).unwrap().id;
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task, worker.id).unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        store
            .record_task_commits(
                task,
                WORKSPACE,
                CommitRepositoryState::Read,
                &[TaskCommit {
                    sha: "1111111111111111111111111111111111111111".into(),
                    verdict: CommitVerdict::Present,
                    subject: title.to_owned(),
                    changed_paths: vec!["src/export.rs".into()],
                    found_in: None,
                    on_default_branch: Some(true),
                }],
                NOW,
            )
            .unwrap();
        store.transition_task(task, TaskState::Review).unwrap();
        task
    }

    fn steps(texts: &[&str]) -> Vec<StepLeft> {
        let texts = texts
            .iter()
            .map(|text| (*text).to_owned())
            .collect::<Vec<_>>();
        read_steps_left(&texts, NOW).unwrap()
    }

    fn release(
        store: &TaskStore,
        task: TaskId,
        steps: &[StepLeft],
    ) -> Result<Vec<TaskId>, TaskStoreError> {
        store
            .record_released_task(
                task,
                "production",
                "main 3333cccc",
                NOW,
                steps,
                &TaskActivityActor::system(),
            )
            .map(|(_, carriers)| carriers)
    }

    fn notes(store: &TaskStore, task: TaskId) -> String {
        store
            .connection()
            .unwrap()
            .prepare("SELECT note FROM task_activity WHERE task_id = ?1 ORDER BY sequence")
            .unwrap()
            .query_map([task.to_string()], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .join("\n")
    }

    fn task_count(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT count(*) FROM tasks", [], |row| row.get(0))
            .unwrap()
    }

    /// The case the operator ruled on: the code is in production and a step is
    /// left, so the task is done and the step is a task.
    #[test]
    fn released_work_closes_and_its_step_is_ready_work_of_its_own() {
        let (store, worker) = hive();
        let task = parked(&store, &worker, "The export page");
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET priority = 'high' WHERE id = ?1",
                [task.to_string()],
            )
            .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO task_importance (task_id, due_on, impact)
                 VALUES (?1, '2033-12-15', 'broken_now')",
                [task.to_string()],
            )
            .unwrap();

        let left = steps(&["Load the 20 regions into production\nDone when the page lists 20."]);
        let carriers = release(&store, task, &left).unwrap();

        let released = store.get_task(task).unwrap();
        assert_eq!(released.state, TaskState::Completed);
        assert_eq!(
            released
                .split_into
                .iter()
                .map(|piece| (piece.task_id, piece.state))
                .collect::<Vec<_>>(),
            [(carriers[0], TaskState::Ready)],
            "the closed task links what it left"
        );
        assert!(notes(&store, task).contains(&format!(
            "Its own work is in production. What is left goes on in a task of its own: {}",
            carriers[0]
        )));

        let step = store.get_task(carriers[0]).unwrap();
        assert_eq!(step.title, "Load the 20 regions into production");
        assert_eq!(step.state, TaskState::Ready);
        assert_eq!(step.workspace.as_str(), WORKSPACE);
        assert_eq!(step.assigned_worker_id, Some(worker.id));
        assert_eq!(step.priority, TaskPriority::High);
        assert!(
            step.description.contains("Done when the page lists 20.")
                && step.description.contains(&task.to_string())
                && step.description.contains("main 3333cccc"),
            "{}",
            step.description
        );
        let importance = step.importance.unwrap();
        assert_eq!(
            importance.due_on,
            Some("2033-12-15".parse::<TaskDueDate>().unwrap())
        );
        assert_eq!(importance.impact, None, "the step is not itself broken");
    }

    /// Queen closes work already parked by sending its own record again with
    /// what is left. The same call sent twice files nothing twice.
    #[test]
    fn a_partial_record_is_made_whole_by_naming_what_is_left_and_once() {
        let (store, worker) = hive();
        let task = parked(&store, &worker, "The export page");
        store
            .record_partial_task_deployment(task, "production", "main 3333cccc", NOW)
            .unwrap();
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::AwaitingRelease,
            "the premise: a partial record leaves it waiting"
        );

        let left = steps(&["Look at the page signed in", "Tell the office it is live"]);
        let carriers = release(&store, task, &left).unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Completed);
        assert_eq!(carriers.len(), 2);

        let tasks = task_count(&store);
        assert_eq!(release(&store, task, &left).unwrap(), carriers);
        assert_eq!(task_count(&store), tasks, "sent again, nothing filed again");
    }

    /// A step somebody else does waits on them by name, also when its
    /// repository has several workers and it is Shared, and comes back.
    #[test]
    fn a_step_somebody_else_does_is_blocked_on_them_and_comes_back() {
        let (store, worker) = hive();
        petal(&store, "Petal 2", "/projects/petal-2");
        let task = parked(&store, &worker, "The export page");
        let left = steps(&[
            "Look at the page on an iPad\nWaiting on: Cora\nNeeds: a look at \
                            the page on an iPad\nRecheck: 2033-05-19T03:33:20Z",
        ]);

        let step = release(&store, task, &left).unwrap()[0];

        let waiting = store.get_task(step).unwrap();
        assert_eq!(waiting.state, TaskState::Blocked);
        let wait = waiting.wait.expect("its wait is on the board");
        assert_eq!(
            (wait.kind, wait.party.as_deref()),
            (TaskWaitKind::Outside, Some("Cora"))
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Completed);

        let resumed = store.resume_cleared_waits(NOW + 86_400).unwrap();
        assert_eq!(resumed.resumed, [step]);
        assert_eq!(store.get_task(step).unwrap().state, TaskState::Ready);
    }

    /// Work that waited on another task is not closed over it silently: the
    /// steps name that task, or the record is refused and nothing is written.
    #[test]
    fn what_released_work_waited_on_is_named_or_the_record_is_refused() {
        let (store, worker) = hive();
        let task = parked(&store, &worker, "The export page");
        let other = store.create_task("The export words", WORKSPACE).unwrap().id;
        store
            .add_task_prerequisite(
                task,
                other,
                "it writes the words the page shows",
                &TaskActivityActor::operator(),
                NOW,
            )
            .unwrap();

        let tasks = task_count(&store);
        let refused = release(&store, task, &steps(&["Look at the page"])).unwrap_err();
        assert!(
            matches!(&refused, TaskStoreError::InvalidStepsLeft(why)
                if why.contains(&other.to_string())),
            "{refused}"
        );
        assert_eq!(task_count(&store), tasks, "no step was filed");
        assert!(store.task_deployments(task).unwrap().is_empty());
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::AwaitingRelease
        );

        let named = steps(&[&other.to_string()]);
        assert_eq!(release(&store, task, &named).unwrap(), [other]);
        let released = store.get_task(task).unwrap();
        assert_eq!(released.state, TaskState::Completed);
        assert!(released.prerequisites.is_empty());
        assert_eq!(task_count(&store), tasks, "the step is the task it named");
    }

    #[test]
    fn a_step_another_task_cannot_carry_is_refused() {
        let (store, worker) = hive();
        let task = parked(&store, &worker, "The export page");
        let closed = store.create_task("Given up", WORKSPACE).unwrap().id;
        store.transition_task(closed, TaskState::Abandoned).unwrap();
        for (carrier, says) in [
            (task, "cannot carry its own step"),
            (closed, "is closed, so it carries nothing"),
            (TaskId::new(), "is not on this board"),
        ] {
            let refused = release(&store, task, &steps(&[&carrier.to_string()])).unwrap_err();
            assert!(refused.to_string().contains(says), "{refused}");
        }
        assert!(store.task_deployments(task).unwrap().is_empty());
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::AwaitingRelease
        );
    }

    /// A staging record finishes nothing, so it leaves nothing either.
    #[test]
    fn a_staging_record_names_no_steps_and_files_none() {
        let (store, worker) = hive();
        let task = parked(&store, &worker, "The export page");
        let tasks = task_count(&store);
        let refused = store
            .record_released_task(
                task,
                "staging",
                "main 3333cccc",
                NOW,
                &steps(&["Look at the page"]),
                &TaskActivityActor::system(),
            )
            .unwrap_err();
        assert!(refused.to_string().contains("names staging"), "{refused}");
        assert_eq!(task_count(&store), tasks);
        assert!(store.task_deployments(task).unwrap().is_empty());
    }

    /// Work in Review has not been accepted, so the record does not close it:
    /// its steps are filed and linked, and its acceptance decides as before.
    #[test]
    fn work_still_in_review_files_its_steps_and_is_not_accepted_by_them() {
        let (store, worker) = hive();
        let task = in_review(&store, &worker, "The export page");
        let carriers = release(&store, task, &steps(&["Look at the page signed in"])).unwrap();
        let reviewed = store.get_task(task).unwrap();
        assert_eq!(reviewed.state, TaskState::Review);
        assert_eq!(reviewed.split_into[0].task_id, carriers[0]);
        assert_eq!(store.get_task(carriers[0]).unwrap().state, TaskState::Ready);
    }

    /// A repository nobody works in leaves the step Ready for Queen to route,
    /// also when the step waits on somebody: a wait needs a worker to come
    /// back to.
    #[test]
    fn a_step_nobody_can_take_stays_ready_for_queen() {
        let (store, worker) = hive();
        let task = parked(&store, &worker, "The export page");
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET workspace = '/projects/elsewhere' WHERE id = ?1",
                [task.to_string()],
            )
            .unwrap();
        let step = release(
            &store,
            task,
            &steps(&["Turn it on\nWaiting on: operator\nNeeds: turn the page on in Settings"]),
        )
        .unwrap()[0];
        let step = store.get_task(step).unwrap();
        assert_eq!(step.state, TaskState::Ready);
        assert_eq!(step.next_move_owner, NextMoveOwner::Queen);
        assert!(step.description.contains("Waiting on: operator"));
    }
}
