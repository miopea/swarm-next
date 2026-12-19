//! Started work waiting behind a busy worker goes to a free one (ADR 0315).
//!
//! Started work stays with the worker that started it, because its branch is
//! in that worker's folder (ADR 0282). When it comes back Ready while that
//! worker is Active on something else, it waits for that task to finish, and
//! a sibling that is free meanwhile cannot take it. Measured over seven days
//! of shared repositories: 249 such returns waited 99 minutes on average.
//!
//! So started work that has waited 15 minutes behind a busy holder returns to
//! its repository's shared work once every commit recorded on the task is
//! pushed. Git is read by the API, which asks this store for the candidates
//! and then moves the ones whose commits it found on a remote branch. The move
//! checks every condition again, so work that started meanwhile stays.
//!
//! ⚠️ IT DOES NOT WAIT FOR A SIBLING TO BE FREE (ADR 0321). A free worker is
//! handed shared work within seconds, and git is read once a minute, so a
//! pass rarely found one: in a day, 9 hand-outs went to a free worker while
//! such work waited, and the pass moved one. Shared, the work is ranked with
//! the rest of the shared work and goes to whoever is free first, its holder
//! included, so the holder's own choice is what the ranking already made it.
//!
//! ⚠️ NOTHING BOUND TO THE HOLDER MOVES WITH THE TASK. A hand-back it owes, a
//! grant or GO for its session, a pending card, or a pin keeps the task where
//! it is. A task with no recorded commit stays too: Swarm cannot show that
//! its work is anywhere but the holder's folder.

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{ControlRoomEventKind, TaskId, WorkerId};

use crate::shared_tasks::{
    parse_task_id, parse_worker_id, release_pinned_holder, repository_label, sharer,
};
use crate::{TaskStore, TaskStoreError, insert_control_room_event};

/// How long started work waits behind its busy holder before a free sibling
/// may take it. Shorter waits keep the worker that has the context.
pub const HAND_ON_AFTER_SECONDS: i64 = 15 * 60;

/// The most branches one return names. A commit can be on many.
const MAX_NAMED_BRANCHES: usize = 5;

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

/// Started work that has waited behind its busy holder long enough. Whether
/// its commits are pushed is git's to say.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WaitingStartedWork {
    pub task_id: TaskId,
    pub holder_id: WorkerId,
    pub holder_name: String,
    /// The holder's folder, where its branches are.
    pub workspace: String,
    /// Every commit recorded on the task, by full SHA.
    pub commits: Vec<String>,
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

/// Every started task, or just `?2`, that may be handed on at `?1`, with its
/// holder, repository and folder, best placed first.
const WAITING_STARTED_WORK: &str = concat!(
    "SELECT t.id, t.assigned_worker_id, profile.name, profile.repository, profile.workspace, ",
    crate::ready_order::ready_place!("t"),
    " AS place
     FROM tasks t
     JOIN worker_profiles profile ON profile.id = t.assigned_worker_id AND ",
    sharer!("profile"),
    " WHERE t.state = 'ready' AND t.removed_at IS NULL AND t.shared_repository IS NULL
       AND (?2 IS NULL OR t.id = ?2)
       AND (SELECT count(*) FROM worker_profiles other
            WHERE other.repository = profile.repository AND ",
    sharer!("other"),
    ") >= 2
       -- Started: it has been Active.
       AND EXISTS (SELECT 1 FROM task_activity started
           WHERE started.task_id = t.id AND started.kind = 'state_changed'
             AND started.to_state IN ('active', 'review', 'awaiting_release'))
       -- Ready since its last move, back from a block or set aside, long enough.
       AND (SELECT back.occurred_at FROM task_activity back
            WHERE back.sequence = (SELECT max(entry.sequence) FROM task_activity entry
                    WHERE entry.task_id = t.id AND entry.kind = 'state_changed')
              AND back.to_state = 'ready') <= ?1 - ?3
       -- Its holder is at work on another task.
       AND EXISTS (SELECT 1 FROM tasks busy
           WHERE busy.assigned_worker_id = t.assigned_worker_id
             AND busy.state = 'active' AND busy.removed_at IS NULL)
       -- Neither the operator's choice nor a pin, a Check's included.
       AND NOT EXISTS (SELECT 1 FROM task_activity routed
           LEFT JOIN task_routes route ON route.activity_sequence = routed.sequence
           WHERE routed.sequence = (SELECT max(entry.sequence) FROM task_activity entry
                   WHERE entry.task_id = t.id AND entry.kind IN ('assigned', 'unassigned'))
             AND (routed.actor_kind = 'operator' OR route.route = 'pinned'))
       -- No hand-back its holder still owes.
       AND NOT EXISTS (SELECT 1 FROM task_returned_reviews r
           WHERE r.task_id = t.id AND r.answered_at IS NULL
             AND r.request_message_id IS NOT NULL
             AND r.request_worker_id = t.assigned_worker_id
             AND NOT ",
    crate::task_waits::returned_review_replaced!("r"),
    ")
       -- No grant or GO still to run in a live session.
       AND NOT EXISTS (SELECT 1 FROM decision_command_grants g
           WHERE g.task_id = t.id AND g.consumed_at IS NULL
             AND EXISTS (SELECT 1 FROM worker_sessions s
                 WHERE s.session_id = g.session_id AND s.ended_at IS NULL))
       AND NOT EXISTS (SELECT 1 FROM queen_go_commands g
           WHERE g.task_id = t.id AND g.consumed_at IS NULL
             AND EXISTS (SELECT 1 FROM worker_sessions s
                 WHERE s.session_id = g.session_id AND s.ended_at IS NULL))
       -- No card still pending on it.
       AND NOT EXISTS (SELECT 1 FROM decision_requests d
           WHERE d.task_id = t.id AND d.state = 'pending')
       AND NOT EXISTS (SELECT 1 FROM task_decision_membership membership
           JOIN decision_requests decision ON decision.id = membership.decision_id
           WHERE membership.task_id = t.id AND decision.state = 'pending')
       -- Nothing it waits on still open.
       AND NOT EXISTS (SELECT 1 FROM task_prerequisites p
           LEFT JOIN tasks upstream ON upstream.id = p.prerequisite_id
           WHERE p.task_id = t.id AND (upstream.id IS NULL
             OR upstream.removed_at IS NOT NULL OR upstream.state != 'completed'))
       -- A commit recorded, so git can say where its work is.
       AND EXISTS (SELECT 1 FROM task_commits c WHERE c.task_id = t.id)
     ORDER BY place, t.id"
);

/// One row of [`WAITING_STARTED_WORK`].
struct Waiting {
    task_id: String,
    holder_id: String,
    holder_name: String,
    repository: String,
    workspace: String,
}

/// The rows of [`WAITING_STARTED_WORK`].
fn waiting(
    transaction: &Transaction<'_>,
    now: i64,
    only: Option<TaskId>,
) -> Result<Vec<Waiting>, TaskStoreError> {
    let mut statement = transaction.prepare(WAITING_STARTED_WORK)?;
    let rows = statement
        .query_map(
            params![now, only.map(|id| id.to_string()), HAND_ON_AFTER_SECONDS],
            |row| {
                Ok(Waiting {
                    task_id: row.get(0)?,
                    holder_id: row.get(1)?,
                    holder_name: row.get(2)?,
                    repository: row.get(3)?,
                    workspace: row.get(4)?,
                })
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

impl TaskStore {
    /// Started work that has waited [`HAND_ON_AFTER_SECONDS`] behind its busy
    /// holder and binds nothing to it (ADR 0315), whether or not a sibling is
    /// free now (ADR 0321). Whether its recorded commits are pushed is for the
    /// caller to read from git in `workspace`.
    ///
    /// # Errors
    /// Returns an error when storage is unavailable.
    pub fn started_work_waiting_on_busy_holders(
        &self,
        now: i64,
    ) -> Result<Vec<WaitingStartedWork>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let rows = waiting(&transaction, now, None)?;
        let mut found = Vec::with_capacity(rows.len());
        for row in rows {
            let commits = {
                let mut statement = transaction.prepare(
                    "SELECT sha FROM task_commits WHERE task_id = ?1 ORDER BY recorded_at, sha",
                )?;
                statement
                    .query_map([&row.task_id], |commit| commit.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?
            };
            found.push(WaitingStartedWork {
                task_id: parse_task_id(&row.task_id)?,
                holder_id: parse_worker_id(&row.holder_id)?,
                holder_name: row.holder_name,
                workspace: row.workspace,
                commits,
            });
        }
        transaction.commit()?;
        Ok(found)
    }

    /// Returns started work to its repository's shared work, its commits
    /// having been found pushed on `branches` (ADR 0315). Every condition of
    /// [`Self::started_work_waiting_on_busy_holders`] is read again, so a task
    /// that started, moved, or changed holder meanwhile stays. Returns whether
    /// it moved.
    ///
    /// # Errors
    /// Returns an error when storage is unavailable.
    pub fn hand_on_started_work(
        &self,
        task_id: TaskId,
        holder_id: WorkerId,
        branches: &[String],
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let Some(row) = waiting(&transaction, now, Some(task_id))?
            .into_iter()
            .find(|row| row.holder_id == holder_id.to_string())
        else {
            return Ok(false);
        };
        let branches: Vec<&str> = branches
            .iter()
            .map(String::as_str)
            .take(MAX_NAMED_BRANCHES)
            .collect();
        release_pinned_holder(&transaction, task_id, &row.holder_id)?;
        transaction.execute(
            "UPDATE tasks SET assigned_worker_id = NULL, shared_repository = ?2,
                 updated_at = unixepoch()
             WHERE id = ?1",
            params![row.task_id, row.repository],
        )?;
        let label = repository_label(&row.repository);
        let worker = &row.holder_name;
        let where_it_is = if branches.is_empty() {
            "Its recorded commits are on the default branch".to_owned()
        } else {
            format!("Its recorded commits are pushed on {}", branches.join(", "))
        };
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, actor_kind, note)
             VALUES (?1, 'unassigned', 'system', ?2)",
            params![
                row.task_id,
                format!(
                    "Returned to the shared work of {label}: it waited {} minutes Ready while \
                     {worker} worked on another task. {where_it_is}, so whoever of {label}'s \
                     workers is free takes it and goes on from there (ADR 0315).",
                    HAND_ON_AFTER_SECONDS / 60
                )
            ],
        )?;
        let sequence = transaction.last_insert_rowid();
        transaction.execute(
            "INSERT INTO task_handed_on_work (activity_sequence, task_id, from_worker_id, branches)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                sequence,
                row.task_id,
                row.holder_id,
                serde_json::to_string(&branches).map_err(|error| {
                    TaskStoreError::IntegrityFailure(format!("branches: {error}"))
                })?
            ],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(true)
    }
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
        CommitRepositoryState, CommitVerdict, HandBackWaits, ProviderKind, TaskActivityActor,
        TaskCommit, TaskId, TaskState, WorkerProfile, WorkerSessionId,
    };

    use super::{HAND_ON_AFTER_SECONDS, HandedOn, handed_on};
    use crate::TaskStore;

    const REPOSITORY: &str = "/projects/petal/.git";
    const SHA: &str = "48118de230481b96d1b39b134e4c2c5cfb947866";
    /// A command Queen's GO allows: a merge of one pull request at its head.
    const GO_COMMAND: &str =
        "gh pr merge 207 --merge --match-head-commit 48118de230481b96d1b39b134e4c2c5cfb947866";

    /// Two workers of one repository. The first holds a task it started,
    /// back Ready, while it is Active on another; the second rests.
    struct Hive {
        store: TaskStore,
        first: WorkerProfile,
        first_session: WorkerSessionId,
        second: WorkerProfile,
        second_session: WorkerSessionId,
        task: TaskId,
        other: TaskId,
    }

    /// How the started task came back Ready.
    #[derive(Clone, Copy)]
    enum Back {
        /// Out of a block it went into while Active.
        FromBlock,
        /// Queen handed its review back, with work to do (ADR 0304).
        HandedBack,
    }

    fn hive(back: Back, commits: bool) -> Hive {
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

        let task = ready(&store, "Started, then waiting");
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
        let leave = match back {
            Back::FromBlock => TaskState::Blocked,
            Back::HandedBack => TaskState::Review,
        };
        store.transition_task(task, leave).unwrap();

        // Its worker goes on with something else.
        let other = ready(&store, "Something else");
        store.assign_task(other, first_session).unwrap();
        store.transition_task(other, TaskState::Active).unwrap();

        match back {
            Back::FromBlock => {
                store.transition_task(task, TaskState::Ready).unwrap();
            }
            Back::HandedBack => {
                store
                    .return_review_waiting_on(
                        task,
                        "Merge main and send me the head.",
                        &HandBackWaits::new(Vec::new(), Vec::new()).unwrap(),
                        &TaskActivityActor::operator(),
                        now(&store),
                        None,
                    )
                    .unwrap();
            }
        }
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Ready);
        Hive {
            store,
            first,
            first_session,
            second,
            second_session,
            task,
            other,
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

    /// The moment the task has waited long enough.
    fn after_the_wait(store: &TaskStore) -> i64 {
        now(store) + HAND_ON_AFTER_SECONDS
    }

    fn waiting(hive: &Hive, at: i64) -> Vec<TaskId> {
        hive.store
            .started_work_waiting_on_busy_holders(at)
            .unwrap()
            .into_iter()
            .map(|work| work.task_id)
            .collect()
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

    fn handed_on_to(store: &TaskStore, task: TaskId, worker: &WorkerProfile) -> Option<HandedOn> {
        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        handed_on(&transaction, task, worker.id).unwrap()
    }

    /// ADR 0315: started work that waited 15 minutes behind its busy worker
    /// goes to the one resting, and its brief names the pushed branch.
    #[test]
    fn started_work_behind_a_busy_worker_goes_to_a_free_one_with_its_branch() {
        let hive = hive(Back::FromBlock, true);
        let store = &hive.store;
        let resting = HashSet::from([hive.second_session]);
        let at = after_the_wait(store);

        assert_eq!(
            waiting(&hive, at - 300),
            Vec::<TaskId>::new(),
            "ten minutes is not long enough"
        );
        let found = store.started_work_waiting_on_busy_holders(at).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].task_id, hive.task);
        assert_eq!(found[0].holder_id, hive.first.id);
        assert_eq!(found[0].workspace, "/projects/petal");
        assert_eq!(found[0].commits, vec![SHA.to_owned()]);

        let branch = vec!["origin/feat/petal".to_owned()];
        assert!(
            store
                .hand_on_started_work(hive.task, hive.first.id, &branch, at)
                .unwrap()
        );
        let returned = store.get_task(hive.task).unwrap();
        assert_eq!(returned.state, TaskState::Ready);
        assert_eq!(returned.assigned_worker_id, None);
        assert_eq!(
            shared_repository(store, hive.task).as_deref(),
            Some(REPOSITORY)
        );
        let history = store.list_task_activity(hive.task, 5).unwrap().events;
        assert!(
            history.iter().any(|entry| entry.note
                == "Returned to the shared work of petal: it waited 15 minutes Ready while \
                    Petal worked on another task. Its recorded commits are pushed on \
                    origin/feat/petal, so whoever of petal's workers is free takes it and goes \
                    on from there (ADR 0315)."),
            "{history:?}"
        );
        assert!(
            !store
                .hand_on_started_work(hive.task, hive.first.id, &branch, at)
                .unwrap(),
            "once"
        );

        let pass = store.settle_shared_work(at, &resting).unwrap();
        assert_eq!(pass.handed_over, vec![(hive.task, hive.second.id)]);
        let brief = store
            .claim_task_dispatches(at, &HashSet::new())
            .unwrap()
            .into_iter()
            .find(|brief| brief.task_id == hive.task)
            .expect("the free worker is briefed");
        assert_eq!(brief.worker_id, hive.second.id);
        assert_eq!(
            brief.handed_on,
            Some(HandedOn {
                from: "Petal".to_owned(),
                branches: branch,
                recorded: true,
            })
        );
        assert!(brief.starts_on_delivery, "a hand-over starts as it lands");

        // Once its new worker has started it, the brief no longer says so.
        store.transition_task(hive.task, TaskState::Active).unwrap();
        store
            .transition_task(hive.task, TaskState::Blocked)
            .unwrap();
        store.transition_task(hive.task, TaskState::Ready).unwrap();
        assert_eq!(handed_on_to(store, hive.task, &hive.second), None);
    }

    /// Started work stays with its holder while nothing shows its work is
    /// anywhere but the holder's folder, or something binds it to the holder.
    #[test]
    fn started_work_stays_while_its_work_or_its_holder_binds_it() {
        let no_commits = hive(Back::FromBlock, false);
        assert_eq!(
            waiting(&no_commits, after_the_wait(&no_commits.store)),
            Vec::<TaskId>::new(),
            "no recorded commit"
        );

        let pinned = hive(Back::FromBlock, true);
        pinned
            .store
            .route_task_as(
                pinned.task,
                pinned.first.id,
                Some("chosen by the operator"),
                &TaskActivityActor::operator(),
            )
            .unwrap();
        assert_eq!(
            waiting(&pinned, after_the_wait(&pinned.store)),
            Vec::<TaskId>::new(),
            "a pin"
        );

        let go = hive(Back::FromBlock, true);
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
        assert_eq!(
            waiting(&go, after_the_wait(&go.store)),
            Vec::<TaskId>::new(),
            "a GO still to run in its holder's session"
        );

        let freed = hive(Back::FromBlock, true);
        let at = after_the_wait(&freed.store);
        assert_eq!(waiting(&freed, at), vec![freed.task]);
        freed
            .store
            .transition_task(freed.other, TaskState::Review)
            .unwrap();
        assert!(
            !freed
                .store
                .hand_on_started_work(freed.task, freed.first.id, &[], at)
                .unwrap(),
            "its holder is free again, and the move reads that"
        );
        assert_eq!(
            freed.store.get_task(freed.task).unwrap().assigned_worker_id,
            Some(freed.first.id)
        );
    }

    /// ADR 0321: with nobody free, started work goes back to shared work all
    /// the same, so the sibling that comes to rest next is offered it ranked
    /// with the rest, and takes it before fresh shared work placed behind it.
    /// A pass that waited for a free sibling rarely saw one: the hand-over
    /// gave it something within seconds.
    #[test]
    fn a_sibling_coming_to_rest_is_offered_started_work_ranked_with_shared_work() {
        let hive = hive(Back::FromBlock, true);
        let store = &hive.store;
        let at = after_the_wait(store);
        let queen = TaskActivityActor::worker(store.ensure_queen("/projects/hive").unwrap().id);
        let fresh = ready(store, "Fresh shared work, placed behind");
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET priority = 'low' WHERE id = ?1",
                [fresh.to_string()],
            )
            .unwrap();
        store
            .route_task_as(fresh, hive.first.id, None, &queen)
            .unwrap();
        assert_eq!(shared_repository(store, fresh).as_deref(), Some(REPOSITORY));

        assert!(
            store
                .hand_on_started_work(hive.task, hive.first.id, &[], at)
                .unwrap(),
            "nobody is free, and it goes back to shared work all the same"
        );
        let nobody = store.settle_shared_work(at, &HashSet::new()).unwrap();
        assert_eq!(nobody.handed_over, Vec::new(), "nobody rests yet");

        let pass = store
            .settle_shared_work(at, &HashSet::from([hive.second_session]))
            .unwrap();
        assert_eq!(pass.handed_over, vec![(hive.task, hive.second.id)]);
        assert_eq!(
            shared_repository(store, fresh).as_deref(),
            Some(REPOSITORY),
            "the fresh work waits its turn"
        );
    }

    /// ADR 0321: shared started work goes back to its holder when the holder
    /// is the first to come to rest, briefed as its own work, so nothing the
    /// holder has is lost by sharing it early.
    #[test]
    fn its_holder_coming_to_rest_first_takes_its_started_work_back() {
        let hive = hive(Back::FromBlock, true);
        let store = &hive.store;
        let at = after_the_wait(store);
        assert!(
            store
                .hand_on_started_work(hive.task, hive.first.id, &[], at)
                .unwrap()
        );

        store
            .transition_task(hive.other, TaskState::Review)
            .unwrap();
        let pass = store
            .settle_shared_work(at, &HashSet::from([hive.first_session]))
            .unwrap();
        assert_eq!(pass.handed_over, vec![(hive.task, hive.first.id)]);
        assert_eq!(
            handed_on_to(store, hive.task, &hive.first),
            None,
            "its own work, with nothing to fetch"
        );
    }

    /// A hand-back its holder still owes keeps the task with that holder: the
    /// answer is that worker's to give (ADR 0304).
    #[test]
    fn an_open_hand_back_keeps_started_work_with_its_holder() {
        let hive = hive(Back::HandedBack, true);
        let at = after_the_wait(&hive.store);
        assert_eq!(waiting(&hive, at), Vec::<TaskId>::new());

        // Withdrawn, nothing else holds it.
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_returned_reviews SET request_worker_id = NULL WHERE task_id = ?1",
                [hive.task.to_string()],
            )
            .unwrap();
        assert_eq!(waiting(&hive, at), vec![hive.task]);
    }
}
