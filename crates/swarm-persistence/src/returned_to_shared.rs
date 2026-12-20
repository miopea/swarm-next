//! Queen returns a task a worker holds to its repository's shared work
//! (ADR 0316).
//!
//! Started work stays with the worker that started it, through Blocked and
//! Ready alike (ADR 0282), and Queen could only name another worker for it. So
//! a worker put to sleep kept every Blocked task it had started, and the
//! operator's "back to the shared queue" had no call to carry it.
//!
//! This takes a Ready or Blocked task from its holder and leaves everything
//! else as it was: its state, its wait, its place. A Blocked task comes back
//! Ready when its wait clears, as it always did, and the first free worker of
//! its repository takes it then. Its wait survives because a wait belongs to
//! the task's last state change, and this writes none.
//!
//! ⚠️ WHAT IS BOUND TO THE HOLDER'S SESSION KEEPS THE TASK. A command card,
//! grant or GO runs only in the session it was given to, and a wait on Queen
//! is answered by a message to the holder. Moving such a task would strand
//! them, so the call refuses and says what to settle first. So does a pin or
//! the operator's own choice of worker: Queen asks them, or assigns it on.
//!
//! Started work moves only with its recorded commits pushed: the API reads git
//! in the holder's folder, and refuses while a recorded commit is not on a remote
//! branch. The worker that takes it is told where the work is.

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{ControlRoomEventKind, TaskActivityActor, TaskId, WorkerId};

use crate::shared_tasks::{
    SharedTaskMark, parse_worker_id, release_holder, repository_label, repository_mark, sharer,
};
use crate::{MAX_PIN_REASON_CHARS, TaskStore, TaskStoreError, insert_control_room_event};

/// Whether the task aliased `$task` is Blocked on Queen's answer. She answers
/// its holder, so it can be answered only while it has one.
macro_rules! answered_by_queen_to_holder {
    ($task:literal) => {
        concat!(
            "(",
            $task,
            ".state = 'blocked' AND ",
            $crate::task_waits::queen_wait_holds!($task),
            ")"
        )
    };
}
pub(crate) use answered_by_queen_to_holder;

/// Whether a command card on the task aliased `$task` is pending, or a grant
/// or GO on it has not run. Each runs only in its holder's session.
macro_rules! bound_to_holders_session {
    ($task:literal) => {
        concat!(
            "(EXISTS (SELECT 1 FROM decision_requests card
                 WHERE card.kind = 'approval' AND card.state = 'pending'
                   AND (card.task_id = ",
            $task,
            ".id OR EXISTS (SELECT 1 FROM task_decision_membership member
                       WHERE member.decision_id = card.id AND member.task_id = ",
            $task,
            ".id)))
               OR EXISTS (SELECT 1 FROM decision_command_grants unrun
                 WHERE unrun.task_id = ",
            $task,
            ".id AND unrun.consumed_at IS NULL)
               OR EXISTS (SELECT 1 FROM queen_go_commands unrun
                 WHERE unrun.task_id = ",
            $task,
            ".id AND unrun.consumed_at IS NULL))"
        )
    };
}
pub(crate) use bound_to_holders_session;

/// The most branches one return names. A commit can be on many.
const MAX_NAMED_BRANCHES: usize = 5;

/// A task a worker holds that Queen may return to its repository's shared work.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HeldTask {
    pub task_id: TaskId,
    pub holder_id: WorkerId,
    pub holder_name: String,
    /// The holder's folder, where its branches are.
    pub workspace: String,
    /// Whether anyone has started it. Work nobody started has no branch.
    pub started: bool,
    /// Every commit recorded on the task, by full SHA.
    pub commits: Vec<String>,
}

/// The task, its holder and why it may not move, read in one place for the
/// look before git and the move after it.
struct Holding {
    state: String,
    holder_id: Option<String>,
    holder_name: Option<String>,
    repository: Option<String>,
    workspace: Option<String>,
    shared_in: Option<String>,
    sharers: i64,
    started: bool,
    /// What the latest line routing it says: 'operator', 'pinned' or neither.
    chosen: Option<String>,
    pin_reason: Option<String>,
    waits_on_queen: bool,
    bound_to_session: bool,
}

const HOLDING: &str = concat!(
    "SELECT t.state, t.assigned_worker_id, profile.name,
            CASE WHEN ",
    sharer!("profile"),
    " THEN profile.repository END, profile.workspace, t.shared_repository,
            (SELECT count(*) FROM worker_profiles other
             WHERE other.repository = profile.repository AND ",
    sharer!("other"),
    "),
            EXISTS (SELECT 1 FROM task_activity started
                WHERE started.task_id = t.id AND started.kind = 'state_changed'
                  AND started.to_state IN ('active', 'review', 'awaiting_release')),
            (SELECT CASE WHEN route.operators_choice = 1
                              OR (routed.actor_kind = 'operator' AND routed.kind = 'assigned')
                         THEN 'operator'
                         WHEN route.route = 'pinned' THEN 'pinned' END
             FROM task_activity routed
             LEFT JOIN task_routes route ON route.activity_sequence = routed.sequence
             WHERE routed.sequence = (SELECT max(entry.sequence) FROM task_activity entry
                     WHERE entry.task_id = t.id AND entry.kind IN ('assigned', 'unassigned'))),
            (SELECT route.reason FROM task_routes route
             WHERE route.activity_sequence = (SELECT max(entry.sequence) FROM task_activity entry
                     WHERE entry.task_id = t.id AND entry.kind IN ('assigned', 'unassigned'))),
            ",
    answered_by_queen_to_holder!("t"),
    ", ",
    bound_to_holders_session!("t"),
    "
     FROM tasks t
     LEFT JOIN worker_profiles profile ON profile.id = t.assigned_worker_id
     WHERE t.id = ?1 AND t.removed_at IS NULL"
);

fn holding(transaction: &Transaction<'_>, id: TaskId) -> Result<Holding, TaskStoreError> {
    transaction
        .query_row(HOLDING, [id.to_string()], |row| {
            Ok(Holding {
                state: row.get(0)?,
                holder_id: row.get(1)?,
                holder_name: row.get(2)?,
                repository: row.get(3)?,
                workspace: row.get(4)?,
                shared_in: row.get(5)?,
                sharers: row.get(6)?,
                started: row.get(7)?,
                chosen: row.get(8)?,
                pin_reason: row.get(9)?,
                waits_on_queen: row.get(10)?,
                bound_to_session: row.get(11)?,
            })
        })
        .optional()?
        .ok_or(TaskStoreError::NotFound)
}

/// Why the task cannot go to shared work, in words that say what to do, or
/// its holder, repository and folder when it can.
fn may_return(holding: Holding) -> Result<(String, String, String, String), String> {
    if !matches!(holding.state.as_str(), "ready" | "blocked") {
        return Err(format!(
            "It is {}: only Ready or Blocked work returns to shared work, so the worker on it \
             finishes or sets it aside first.",
            holding.state
        ));
    }
    let (Some(holder_id), Some(holder)) = (holding.holder_id, holding.holder_name) else {
        return Err(match holding.shared_in {
            Some(repository) => format!(
                "It is already in the shared work of {}.",
                repository_label(&repository)
            ),
            None => "Nobody holds it. Assign it with worker_id, which shares it where its \
                     worker's repository is shared."
                .to_owned(),
        });
    };
    let (Some(repository), Some(workspace), true) =
        (holding.repository, holding.workspace, holding.sharers >= 2)
    else {
        return Err(format!(
            "{holder} is the only worker of its repository, so there is no shared work to return \
             it to. Assign it to another worker with worker_id."
        ));
    };
    match holding.chosen.as_deref() {
        Some("pinned") => {
            return Err(format!(
                "It is pinned to {holder}: \"{}\". Assign it to another worker with worker_id, \
                 or leave it.",
                holding.pin_reason.unwrap_or_default()
            ));
        }
        Some("operator") => {
            return Err(format!(
                "The operator chose {holder} for it. Ask them before it goes back to shared work."
            ));
        }
        _ => {}
    }
    if holding.waits_on_queen {
        return Err(format!(
            "It waits on your answer, which goes to {holder}: answer first, then return it."
        ));
    }
    if holding.bound_to_session {
        return Err(format!(
            "A command card, grant or GO on it runs only in {holder}'s session: let it be \
             answered and run, or withdrawn, first."
        ));
    }
    Ok((holder_id, holder, repository, workspace))
}

fn commits(transaction: &Transaction<'_>, id: TaskId) -> Result<Vec<String>, TaskStoreError> {
    let mut statement = transaction
        .prepare("SELECT sha FROM task_commits WHERE task_id = ?1 ORDER BY recorded_at, sha")?;
    let commits = statement
        .query_map([id.to_string()], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(commits)
}

impl TaskStore {
    /// The task's holder and what git must show before it can return to its
    /// repository's shared work, or why it cannot (ADR 0316).
    ///
    /// # Errors
    /// Returns `NotFound` for a task that does not exist, and an error when
    /// storage is unavailable. A refusal is the inner `Err`, in words that say
    /// what to do instead.
    pub fn held_task_for_shared(
        &self,
        id: TaskId,
    ) -> Result<Result<HeldTask, String>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let holding = holding(&transaction, id)?;
        let started = holding.started;
        let (holder_id, holder_name, _, workspace) = match may_return(holding) {
            Ok(found) => found,
            Err(refused) => return Ok(Err(refused)),
        };
        let commits = commits(&transaction, id)?;
        transaction.commit()?;
        Ok(Ok(HeldTask {
            task_id: id,
            holder_id: parse_worker_id(&holder_id)?,
            holder_name,
            workspace,
            started,
            commits,
        }))
    }

    /// Returns the task `holder_id` holds to its repository's shared work, with
    /// its state and wait as they are (ADR 0316). For started work, `branches`
    /// are where git found its recorded commits pushed. Every rule of
    /// [`Self::held_task_for_shared`] is read again, and a task that changed
    /// hands meanwhile stays.
    ///
    /// # Errors
    /// Returns an error when storage is unavailable. A refusal, a reason empty
    /// or too long among them, is the inner `Err`.
    pub fn return_held_task_to_shared(
        &self,
        id: TaskId,
        holder_id: WorkerId,
        branches: &[String],
        reason: &str,
        actor: &TaskActivityActor,
    ) -> Result<Result<SharedTaskMark, String>, TaskStoreError> {
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().count() > MAX_PIN_REASON_CHARS {
            return Ok(Err(format!(
                "Say why it goes back to shared work, in 1 to {MAX_PIN_REASON_CHARS} characters."
            )));
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let holding = holding(&transaction, id)?;
        let started = holding.started;
        let (holder, holder_name, repository, _) = match may_return(holding) {
            Ok(found) => found,
            Err(refused) => return Ok(Err(refused)),
        };
        if holder != holder_id.to_string() {
            return Ok(Err(format!(
                "It changed hands while git was read: {holder_name} holds it now. Read it again."
            )));
        }
        let recorded = !commits(&transaction, id)?.is_empty();
        let branches: Vec<&str> = branches
            .iter()
            .map(String::as_str)
            .take(MAX_NAMED_BRANCHES)
            .collect();
        release_holder(&transaction, id)?;
        transaction.execute(
            "UPDATE tasks SET assigned_worker_id = NULL, shared_repository = ?2,
                 updated_at = unixepoch()
             WHERE id = ?1",
            params![id.to_string(), repository],
        )?;
        let label = repository_label(&repository);
        let work = match (started, recorded, branches.is_empty()) {
            (false, _, _) => String::new(),
            (true, false, _) => format!(
                " It recorded no commits: what {holder_name} did is in its history, and anything \
                 it did not commit stays in {holder_name}'s folder."
            ),
            (true, true, true) => " Its recorded commits are on the default branch.".to_owned(),
            (true, true, false) => format!(
                " Its recorded commits are pushed on {}.",
                branches.join(", ")
            ),
        };
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, actor_kind, actor_id, note)
             VALUES (?1, 'unassigned', ?2, ?3, ?4)",
            params![
                id.to_string(),
                actor.kind.to_string(),
                actor.id.as_deref(),
                format!(
                    "Returned from {holder_name} to the shared work of {label}: {reason}.{work} \
                     Its state and its wait are as they were, and whoever of {label}'s workers \
                     is free takes it once it is Ready (ADR 0316)."
                )
            ],
        )?;
        if started {
            // The worker that takes it is told where the work is (`handed_on`).
            transaction.execute(
                "INSERT INTO task_handed_on_work (activity_sequence, task_id, from_worker_id, branches)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    transaction.last_insert_rowid(),
                    id.to_string(),
                    holder,
                    serde_json::to_string(&branches).map_err(|error| {
                        TaskStoreError::IntegrityFailure(format!("branches: {error}"))
                    })?
                ],
            )?;
        }
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        let mark = repository_mark(&transaction, &repository)?;
        transaction.commit()?;
        Ok(Ok(mark))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use swarm_domain::{
        CommitRepositoryState, CommitVerdict, ProviderKind, TaskActivityActor, TaskCommit, TaskId,
        TaskState, TaskWaitKind, WorkerProfile, WorkerSessionId,
    };

    use crate::{HandedOn, TaskStore};

    const REPOSITORY: &str = "/projects/petal/.git";
    const SHA: &str = "48118de230481b96d1b39b134e4c2c5cfb947866";
    const BRANCH: &str = "origin/feat/half";
    /// A command Queen's GO allows: a merge of one pull request at its head.
    const GO_COMMAND: &str =
        "gh pr merge 207 --merge --match-head-commit 48118de230481b96d1b39b134e4c2c5cfb947866";

    /// Two workers of one repository. The first started a task and blocked it
    /// on an outside party; the second rests.
    struct Hive {
        store: TaskStore,
        queen: TaskActivityActor,
        first: WorkerProfile,
        second: WorkerProfile,
        second_session: WorkerSessionId,
        task: TaskId,
        recheck: i64,
    }

    fn hive(commits: bool) -> Hive {
        let store = TaskStore::in_memory().unwrap();
        let queen = TaskActivityActor::worker(store.ensure_queen("/projects/hive").unwrap().id);
        let first = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/projects/petal",
                false,
                1,
            )
            .unwrap();
        let second = store
            .create_worker(
                "Petal 2",
                ProviderKind::ClaudeCode,
                "/projects/petal-2",
                false,
                2,
            )
            .unwrap();
        for worker in [&first, &second] {
            store
                .set_worker_repository(worker.id, Some(REPOSITORY))
                .unwrap();
        }
        let first_session = WorkerSessionId::new();
        store.bind_worker_session(first.id, first_session).unwrap();
        let second_session = WorkerSessionId::new();
        store
            .bind_worker_session(second.id, second_session)
            .unwrap();

        let task = ready(&store, "Started, then blocked");
        store.route_task_as(task, first.id, None, &queen).unwrap();
        let pass = store
            .settle_shared_work(1, &HashSet::from([first_session]))
            .unwrap();
        assert_eq!(pass.handed_over, vec![(task, first.id)]);
        store.transition_task(task, TaskState::Active).unwrap();
        if commits {
            store
                .record_task_commits(
                    task,
                    "/projects/petal",
                    CommitRepositoryState::Read,
                    &[TaskCommit {
                        sha: SHA.to_owned(),
                        verdict: CommitVerdict::Present,
                        subject: "Half the work".to_owned(),
                        changed_paths: vec!["src/lib.rs".to_owned()],
                        found_in: None,
                        on_default_branch: Some(false),
                    }],
                    1,
                )
                .unwrap();
        }
        let recheck = now(&store) + 2 * 86_400;
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Waiting on: the vendor\nNeeds: the new key\nRecheck: {}",
                    swarm_domain::format_rfc3339_seconds(recheck)
                ),
            )
            .unwrap();
        Hive {
            store,
            queen,
            first,
            second,
            second_session,
            task,
            recheck,
        }
    }

    fn ready(store: &TaskStore, title: &str) -> TaskId {
        let task = store.create_task(title, "/projects/petal").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        task.id
    }

    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    fn shared_repository(store: &TaskStore, task: TaskId) -> Option<String> {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT shared_repository FROM tasks WHERE id = ?1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// The kind, actor and note of the task's latest line taking it from or
    /// giving it to a worker.
    fn routing_line(store: &TaskStore, task: TaskId) -> (String, Option<String>, String) {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT kind, actor_id, coalesce(note, '') FROM task_activity
                 WHERE task_id = ?1 AND kind IN ('assigned', 'unassigned')
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }

    /// Returns the task as Queen, with the branches git found.
    fn give_back(hive: &Hive, branches: &[String]) -> Result<(), String> {
        hive.store
            .return_held_task_to_shared(
                hive.task,
                hive.first.id,
                branches,
                "Petal is put to sleep",
                &hive.queen,
            )
            .unwrap()
            .map(|_| ())
    }

    /// Clears the wait, then hands the task to the worker resting, and returns
    /// what its brief says of where the work is.
    fn after_the_wait(hive: &Hive) -> Option<HandedOn> {
        let store = &hive.store;
        let resumed = store.resume_cleared_waits(hive.recheck).unwrap();
        assert_eq!(resumed.resumed, vec![hive.task], "the wait brings it back");
        assert_eq!(store.get_task(hive.task).unwrap().state, TaskState::Ready);
        assert_eq!(
            shared_repository(store, hive.task).as_deref(),
            Some(REPOSITORY)
        );
        let pass = store
            .settle_shared_work(hive.recheck, &HashSet::from([hive.second_session]))
            .unwrap();
        assert_eq!(pass.handed_over, vec![(hive.task, hive.second.id)]);
        let brief = store
            .claim_task_dispatches(hive.recheck, &HashSet::new())
            .unwrap()
            .into_iter()
            .find(|brief| brief.task_id == hive.task)
            .expect("the free worker is briefed");
        assert_eq!(brief.worker_id, hive.second.id);
        brief.handed_on
    }

    /// ADR 0316: Queen returns a Blocked task its worker started to shared
    /// work in one call. It stays Blocked with its wait, comes back Ready when
    /// the wait clears, and goes to the free worker, told where the work is.
    #[test]
    fn a_blocked_task_returns_to_shared_work_with_its_wait_and_goes_out_when_it_clears() {
        let hive = hive(true);
        let store = &hive.store;

        let held = store.held_task_for_shared(hive.task).unwrap().unwrap();
        assert_eq!(held.holder_id, hive.first.id);
        assert_eq!(held.holder_name, "Petal");
        assert_eq!(held.workspace, "/projects/petal");
        assert!(held.started);
        assert_eq!(held.commits, vec![SHA.to_owned()]);

        let mark = store
            .return_held_task_to_shared(
                hive.task,
                hive.first.id,
                &[BRANCH.to_owned()],
                "Petal is put to sleep",
                &hive.queen,
            )
            .unwrap()
            .unwrap();
        assert_eq!(mark.workers.len(), 2);

        let task = store.get_task(hive.task).unwrap();
        assert_eq!(task.state, TaskState::Blocked, "its state is kept");
        assert_eq!(task.assigned_worker_id, None);
        assert_eq!(
            shared_repository(store, hive.task).as_deref(),
            Some(REPOSITORY)
        );
        let wait = task.wait.expect("its wait is kept");
        assert_eq!(wait.kind, TaskWaitKind::Outside);
        assert_eq!(wait.resume_at, Some(hive.recheck));
        let (kind, actor, note) = routing_line(store, hive.task);
        assert_eq!(kind, "unassigned");
        assert_eq!(actor, hive.queen.id);
        assert!(
            note.contains(
                "Returned from Petal to the shared work of petal: Petal is put to sleep."
            ) && note.contains("pushed on origin/feat/half"),
            "{note}"
        );

        let early = store
            .settle_shared_work(hive.recheck - 60, &HashSet::from([hive.second_session]))
            .unwrap();
        assert!(
            early.handed_over.is_empty(),
            "nothing goes out while it waits"
        );
        assert!(
            store
                .resume_cleared_waits(hive.recheck - 60)
                .unwrap()
                .resumed
                .is_empty(),
            "its wait still decides when it comes back"
        );

        assert_eq!(
            after_the_wait(&hive),
            Some(HandedOn {
                from: "Petal".to_owned(),
                branches: vec![BRANCH.to_owned()],
                recorded: true,
            })
        );
    }

    /// Started work with no recorded commit returns too, and the worker that
    /// takes it is told nothing was committed, not that it is on main.
    #[test]
    fn started_work_with_no_commit_returns_and_its_brief_says_so() {
        let hive = hive(false);
        let held = hive.store.held_task_for_shared(hive.task).unwrap().unwrap();
        assert!(held.started && held.commits.is_empty());
        give_back(&hive, &[]).unwrap();
        let (_, _, note) = routing_line(&hive.store, hive.task);
        assert!(note.contains("It recorded no commits"), "{note}");
        assert_eq!(
            after_the_wait(&hive),
            Some(HandedOn {
                from: "Petal".to_owned(),
                branches: Vec::new(),
                recorded: false,
            })
        );
    }

    /// What a brief to this worker would say of where the work is.
    fn told(hive: &Hive, worker: &WorkerProfile) -> Option<HandedOn> {
        let mut connection = hive.store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        crate::handed_on_work::handed_on(&transaction, hive.task, worker.id).unwrap()
    }

    /// Its branch is in its own worker's folder, so if that worker takes it
    /// back it is told of nothing to fetch. Another worker is.
    #[test]
    fn a_worker_that_takes_its_own_work_back_is_told_of_nothing_to_fetch() {
        let hive = hive(true);
        give_back(&hive, &[BRANCH.to_owned()]).unwrap();
        assert_eq!(told(&hive, &hive.first), None);
        assert!(told(&hive, &hive.second).is_some());
    }

    /// Once its new worker has started it the work is in that worker's folder,
    /// so a later brief no longer sends it to the old branch.
    #[test]
    fn a_worker_that_has_started_returned_work_is_not_sent_to_the_old_branch() {
        let hive = hive(true);
        give_back(&hive, &[BRANCH.to_owned()]).unwrap();
        assert!(after_the_wait(&hive).is_some());
        for state in [TaskState::Active, TaskState::Blocked, TaskState::Ready] {
            hive.store.transition_task(hive.task, state).unwrap();
        }
        assert_eq!(told(&hive, &hive.second), None);
    }

    /// Why a task cannot go back to shared work, as the call says it.
    fn refused(hive: &Hive) -> String {
        hive.store
            .held_task_for_shared(hive.task)
            .unwrap()
            .expect_err("it stays with its holder")
    }

    /// A return with no reason, for a holder that changed, of work being done,
    /// to a repository with one worker or of work already shared is refused,
    /// and says what to do instead.
    #[test]
    fn a_return_that_cannot_happen_says_what_to_do_instead() {
        let reasonless = hive(true);
        let empty = reasonless
            .store
            .return_held_task_to_shared(
                reasonless.task,
                reasonless.first.id,
                &[],
                "  ",
                &reasonless.queen,
            )
            .unwrap();
        assert!(matches!(empty, Err(text) if text.starts_with("Say why")));

        let moved = hive(true);
        let wrong_holder = moved
            .store
            .return_held_task_to_shared(
                moved.task,
                moved.second.id,
                &[],
                "Petal is put to sleep",
                &moved.queen,
            )
            .unwrap();
        assert!(matches!(wrong_holder, Err(text) if text.contains("changed hands")));
        assert_eq!(
            moved.store.get_task(moved.task).unwrap().assigned_worker_id,
            Some(moved.first.id),
            "a refused move changes nothing"
        );

        let active = hive(true);
        active
            .store
            .transition_task(active.task, TaskState::Ready)
            .unwrap();
        active
            .store
            .transition_task(active.task, TaskState::Active)
            .unwrap();
        assert!(refused(&active).starts_with("It is active"));

        let alone = hive(true);
        alone
            .store
            .set_worker_repository(alone.second.id, None)
            .unwrap();
        assert!(refused(&alone).starts_with("Petal is the only worker"));

        let shared = hive(true);
        give_back(&shared, &[BRANCH.to_owned()]).unwrap();
        assert!(refused(&shared).starts_with("It is already in the shared work of petal"));
    }

    /// What only its holder can settle keeps the task with its holder: the
    /// operator's choice, a pin, a wait on Queen's answer, and a GO for its
    /// session.
    #[test]
    fn what_binds_a_task_to_its_holder_keeps_it_there() {
        let chosen = hive(true);
        chosen
            .store
            .route_task_as(
                chosen.task,
                chosen.first.id,
                None,
                &TaskActivityActor::operator(),
            )
            .unwrap();
        assert!(refused(&chosen).starts_with("The operator chose Petal"));

        // Queen's pin holds where the workers differ in kind (ADR 0200). The
        // operator's own pin is their choice, above (ADR 0333).
        let pinned = hive(true);
        pinned
            .store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_profiles SET provider = 'codex' WHERE id = ?1",
                [pinned.second.id.to_string()],
            )
            .unwrap();
        pinned
            .store
            .route_task_as(
                pinned.task,
                pinned.first.id,
                Some("Only Petal has the signed-in browser"),
                &pinned.queen,
            )
            .unwrap();
        assert!(refused(&pinned).starts_with("It is pinned to Petal"));

        let on_queen = hive(true);
        on_queen
            .store
            .transition_task(on_queen.task, TaskState::Ready)
            .unwrap();
        on_queen
            .store
            .transition_task(on_queen.task, TaskState::Active)
            .unwrap();
        on_queen
            .store
            .transition_task_with_note(
                on_queen.task,
                TaskState::Blocked,
                "Waiting on: Queen\nNeeds: her GO on the exact head",
            )
            .unwrap();
        assert!(refused(&on_queen).starts_with("It waits on your answer"));

        let go = hive(true);
        go.store.transition_task(go.task, TaskState::Ready).unwrap();
        go.store.set_queen_grants(true, 1).unwrap();
        go.store
            .send_queen_go(
                go.task,
                go.first.id,
                "Go ahead.",
                GO_COMMAND,
                now(&go.store),
            )
            .unwrap();
        assert!(refused(&go).starts_with("A command card, grant or GO on it"));
    }
}
