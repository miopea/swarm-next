//! A production deployment runs the hook its operator set for the folder
//! (ADR 0317).
//!
//! Some work is not finished when it ships: an outside tracker still says it
//! is being built until somebody moves it. Swarm knows the moment it ships,
//! because a worker records the deployment. So the operator may name a
//! program for the tasks under a folder, and Swarm runs it once for each
//! whole-task production deployment recorded on one of them.
//!
//! This store keeps the queue. A run is queued in the same transaction as the
//! deployment row that causes it, so a crash between the two cannot lose one,
//! and a deployment recorded again is not a second run. The API claims a run,
//! finds the hook, runs it and says how it went here. What the hook printed
//! goes on the task's history.
//!
//! ⚠️ A HOOK MAY RUN MORE THAN ONCE for one deployment: after a failure, and
//! after a run the API never finished. The contract asks hooks to make each
//! write only when it is still needed (docs/deployment-hooks.md).

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{ControlRoomEventKind, TaskId};

use crate::{TaskStore, TaskStoreError, insert_control_room_event, parse_domain_id};

/// How many times a run is tried before Swarm stops and says so on the task.
pub const MAX_HOOK_ATTEMPTS: i64 = 3;

/// A run still marked running this long after it was claimed was left by an
/// API that stopped. Far past the API's own time limit on a hook.
const STALE_RUN_SECONDS: i64 = 600;

/// The most of a hook's words one history line keeps.
const MAX_SAID_CHARS: usize = 1_500;

/// Adds the queue of hook runs, one per production deployment.
pub(crate) fn migrate_deployment_hooks(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS deployment_hook_runs (
             deployment_id TEXT PRIMARY KEY
                 REFERENCES task_deployments(id) ON DELETE CASCADE,
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             state TEXT NOT NULL
                 CHECK (state IN ('queued', 'running', 'done', 'failed', 'no_hook')),
             attempts INTEGER NOT NULL DEFAULT 0
                 CHECK (attempts BETWEEN 0 AND 3),
             available_at INTEGER NOT NULL,
             hook TEXT,
             last_error TEXT,
             created_at INTEGER NOT NULL DEFAULT (unixepoch()),
             updated_at INTEGER NOT NULL DEFAULT (unixepoch())
         );
         CREATE INDEX IF NOT EXISTS deployment_hook_runs_due
             ON deployment_hook_runs(state, available_at);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Queues the run a new deployment row causes, inside the transaction that
/// wrote the row. Only a whole-task production deployment causes one.
pub(crate) fn queue_hook_run(
    transaction: &Transaction<'_>,
    deployment_id: &str,
    task_id: TaskId,
    recorded_at: i64,
) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT OR IGNORE INTO deployment_hook_runs
             (deployment_id, task_id, state, available_at)
         VALUES (?1, ?2, 'queued', ?3)",
        params![deployment_id, task_id.to_string(), recorded_at],
    )?;
    Ok(())
}

/// One claimed run: the deployment and the task it was recorded on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeploymentHookRun {
    pub deployment_id: String,
    pub task_id: TaskId,
    /// The task's folder, which picks the hook and where it runs.
    pub workspace: String,
    pub environment: String,
    pub reference: String,
    pub deployed_at: i64,
    /// This try, counted from 1.
    pub attempt: i64,
}

/// How a claimed run went.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HookRunOutcome {
    /// No hook is set for the task's folder. Nothing goes on the task.
    NoHook,
    /// The hook ran and exited 0. What it printed, if anything, goes on the
    /// task.
    Ran { hook: String, said: String },
    /// The hook was not run and trying again would not change that, such as a
    /// program that no longer matches its configured digest.
    Refused { hook: String, why: String },
    /// The hook failed and may succeed later. Tried again until
    /// [`MAX_HOOK_ATTEMPTS`].
    Failed { hook: String, why: String },
}

impl TaskStore {
    /// Claims the oldest run that is due, or one an API left running.
    ///
    /// # Errors
    /// Returns an error when the queue cannot be read or written.
    pub fn claim_deployment_hook_run(
        &self,
        now: i64,
    ) -> Result<Option<DeploymentHookRun>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let claimed = transaction
            .query_row(
                "SELECT deployment_id FROM deployment_hook_runs
                 WHERE attempts < ?2
                   AND ((state = 'queued' AND available_at <= ?1)
                     OR (state = 'running' AND updated_at <= ?1 - ?3))
                 ORDER BY available_at, created_at, deployment_id LIMIT 1",
                params![now, MAX_HOOK_ATTEMPTS, STALE_RUN_SECONDS],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(deployment_id) = claimed else {
            return Ok(None);
        };
        transaction.execute(
            "UPDATE deployment_hook_runs
             SET state = 'running', attempts = attempts + 1, updated_at = ?2
             WHERE deployment_id = ?1",
            params![deployment_id, now],
        )?;
        let run = transaction.query_row(
            "SELECT run.deployment_id, run.task_id, task.workspace, deployment.environment,
                    deployment.reference, deployment.deployed_at, run.attempts
               FROM deployment_hook_runs run
               JOIN task_deployments deployment ON deployment.id = run.deployment_id
               JOIN tasks task ON task.id = run.task_id
              WHERE run.deployment_id = ?1",
            [&deployment_id],
            |row| {
                Ok(DeploymentHookRun {
                    deployment_id: row.get(0)?,
                    task_id: parse_domain_id::<TaskId>(&row.get::<_, String>(1)?)?,
                    workspace: row.get(2)?,
                    environment: row.get(3)?,
                    reference: row.get(4)?,
                    deployed_at: row.get(5)?,
                    attempt: row.get(6)?,
                })
            },
        )?;
        transaction.commit()?;
        Ok(Some(run))
    }

    /// Records how a claimed run went, and says so on its task when there is
    /// something to say. A run not marked running is left as it is.
    ///
    /// # Errors
    /// Returns an error when the queue or the task's history cannot be written.
    pub fn finish_deployment_hook_run(
        &self,
        deployment_id: &str,
        outcome: &HookRunOutcome,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let running = transaction
            .query_row(
                "SELECT run.task_id, run.attempts, deployment.environment
                   FROM deployment_hook_runs run
                   JOIN task_deployments deployment ON deployment.id = run.deployment_id
                  WHERE run.deployment_id = ?1 AND run.state = 'running'",
                [deployment_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((task_id, attempts, environment)) = running else {
            return Ok(());
        };
        let (state, hook, error, available_at, note) = match outcome {
            HookRunOutcome::NoHook => ("no_hook", None, None, now, None),
            HookRunOutcome::Ran { hook, said } => {
                let said = bounded(said.trim());
                let note = (!said.is_empty()).then(|| {
                    format!("The deployment hook \"{hook}\" ran after the {environment} deployment: {said}")
                });
                ("done", Some(hook), None, now, note)
            }
            HookRunOutcome::Refused { hook, why } => {
                let why = bounded(why.trim());
                let note = format!(
                    "The deployment hook \"{hook}\" did not run after the {environment} deployment: {why}"
                );
                ("failed", Some(hook), Some(why), now, Some(note))
            }
            HookRunOutcome::Failed { hook, why } if attempts < MAX_HOOK_ATTEMPTS => {
                let retry_after = if attempts <= 1 { 60 } else { 300 };
                let why = bounded(why.trim());
                ("queued", Some(hook), Some(why), now + retry_after, None)
            }
            HookRunOutcome::Failed { hook, why } => {
                let why = bounded(why.trim());
                let note = format!(
                    "The deployment hook \"{hook}\" failed {attempts} times after the {environment} deployment, and Swarm stopped trying: {why}"
                );
                ("failed", Some(hook), Some(why), now, Some(note))
            }
        };
        transaction.execute(
            "UPDATE deployment_hook_runs
             SET state = ?2, hook = coalesce(?3, hook), last_error = ?4,
                 available_at = ?5, updated_at = ?6
             WHERE deployment_id = ?1",
            params![deployment_id, state, hook, error, available_at, now],
        )?;
        if let Some(note) = note {
            transaction.execute(
                "INSERT INTO task_activity (task_id, kind, note, actor_kind)
                 VALUES (?1, 'noted', ?2, 'system')",
                params![task_id, note],
            )?;
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(())
    }
}

/// At most [`MAX_SAID_CHARS`] characters, cut on a character boundary.
fn bounded(text: &str) -> String {
    match text.char_indices().nth(MAX_SAID_CHARS) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{TaskActivityKind, TaskId, TaskState};

    use super::{DeploymentHookRun, HookRunOutcome, MAX_HOOK_ATTEMPTS};
    use crate::TaskStore;

    const NOW: i64 = 2_000_000_000;

    fn reviewed_task(store: &TaskStore) -> TaskId {
        let task = store
            .create_task("Ship the page", "/projects/petal-2")
            .unwrap();
        for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
            store.transition_task(task.id, state).unwrap();
        }
        task.id
    }

    fn notes(store: &TaskStore, task: TaskId) -> Vec<String> {
        store
            .list_task_activity(task, 50)
            .unwrap()
            .events
            .into_iter()
            .filter(|event| event.kind == TaskActivityKind::Noted)
            .map(|event| event.note)
            .collect()
    }

    fn claim(store: &TaskStore, now: i64) -> Option<DeploymentHookRun> {
        store.claim_deployment_hook_run(now).unwrap()
    }

    /// One run for each new whole-task production deployment, and none for a
    /// part, staging, a development build, a release tag or the same record
    /// made again.
    #[test]
    fn only_a_new_whole_task_production_deployment_queues_a_run() {
        let store = TaskStore::in_memory().unwrap();
        let task = reviewed_task(&store);
        store
            .record_partial_task_deployment(task, "production", "half of it", NOW)
            .unwrap();
        for environment in ["staging", "development (this Hive)", "release"] {
            store
                .record_task_deployment(task, environment, "build 7", NOW)
                .unwrap();
        }
        assert_eq!(claim(&store, NOW + 10), None);

        let deployment = store
            .record_task_deployment(task, "production (the public site)", "build 7", NOW)
            .unwrap();
        store
            .record_task_deployment(task, "production (the public site)", "build 7", NOW)
            .unwrap();
        let run = claim(&store, NOW + 10).unwrap();
        assert_eq!(run.deployment_id, deployment.id);
        assert_eq!(run.task_id, task);
        assert_eq!(run.workspace, "/projects/petal-2");
        assert_eq!(run.environment, "production (the public site)");
        assert_eq!(run.reference, "build 7");
        assert_eq!(run.attempt, 1);
        assert_eq!(claim(&store, NOW + 20), None);
    }

    /// What the hook printed goes on the task. A hook with nothing to say, or
    /// no hook at all, leaves the history alone.
    #[test]
    fn a_run_says_on_the_task_what_its_hook_printed() {
        let store = TaskStore::in_memory().unwrap();
        let task = reviewed_task(&store);
        let quiet = store
            .record_task_deployment(task, "production", "build 7", NOW)
            .unwrap();
        let spoke = store
            .record_task_deployment(task, "production", "build 8", NOW)
            .unwrap();
        let unhooked = store
            .record_task_deployment(task, "production", "build 9", NOW)
            .unwrap();
        let ran = |said: &str| HookRunOutcome::Ran {
            hook: "tracker".to_owned(),
            said: said.to_owned(),
        };
        for (deployment, outcome) in [
            (&quiet.id, ran("  \n")),
            (&spoke.id, ran("Moved item w-1207-07 to ready to check.\n")),
            (&unhooked.id, HookRunOutcome::NoHook),
        ] {
            let run = claim(&store, NOW + 10).unwrap();
            assert_eq!(&run.deployment_id, deployment);
            store
                .finish_deployment_hook_run(deployment, &outcome, NOW + 11)
                .unwrap();
        }
        assert_eq!(
            notes(&store, task),
            vec![
                "The deployment hook \"tracker\" ran after the production deployment: Moved item w-1207-07 to ready to check."
                    .to_owned()
            ]
        );
        assert_eq!(claim(&store, NOW + 4_000), None);
    }

    /// A failure is tried again a minute later, then five minutes later, and
    /// the third says on the task that Swarm stopped. A refusal is final at
    /// once.
    #[test]
    fn a_failing_hook_is_tried_three_times_and_a_refused_one_once() {
        let store = TaskStore::in_memory().unwrap();
        let task = reviewed_task(&store);
        let failing = store
            .record_task_deployment(task, "production", "build 7", NOW)
            .unwrap();
        let failed = HookRunOutcome::Failed {
            hook: "tracker".to_owned(),
            why: "exit status 1: the tracker answered 502".to_owned(),
        };
        let mut now = NOW;
        for (attempt, wait) in [(1, 60), (2, 300)] {
            let run = claim(&store, now).unwrap();
            assert_eq!(run.attempt, attempt);
            store
                .finish_deployment_hook_run(&failing.id, &failed, now)
                .unwrap();
            assert_eq!(claim(&store, now + wait - 1), None);
            now += wait;
        }
        assert_eq!(claim(&store, now).unwrap().attempt, MAX_HOOK_ATTEMPTS);
        store
            .finish_deployment_hook_run(&failing.id, &failed, now)
            .unwrap();
        assert_eq!(claim(&store, now + 4_000), None);

        let refused = store
            .record_task_deployment(task, "production", "build 8", NOW)
            .unwrap();
        claim(&store, now).unwrap();
        store
            .finish_deployment_hook_run(
                &refused.id,
                &HookRunOutcome::Refused {
                    hook: "tracker".to_owned(),
                    why: "its program is not the one configured".to_owned(),
                },
                now,
            )
            .unwrap();
        assert_eq!(claim(&store, now + 4_000), None);
        assert_eq!(
            notes(&store, task),
            vec![
                "The deployment hook \"tracker\" failed 3 times after the production deployment, and Swarm stopped trying: exit status 1: the tracker answered 502".to_owned(),
                "The deployment hook \"tracker\" did not run after the production deployment: its program is not the one configured".to_owned(),
            ]
        );
    }

    /// A run an API claimed and never finished is claimed again once it is
    /// stale, and a late finish of a run no longer marked running changes
    /// nothing.
    #[test]
    fn a_run_left_running_is_claimed_again() {
        let store = TaskStore::in_memory().unwrap();
        let task = reviewed_task(&store);
        let deployment = store
            .record_task_deployment(task, "production", "build 7", NOW)
            .unwrap();
        assert_eq!(claim(&store, NOW).unwrap().attempt, 1);
        assert_eq!(claim(&store, NOW + 599), None);
        assert_eq!(claim(&store, NOW + 600).unwrap().attempt, 2);
        let said = HookRunOutcome::Ran {
            hook: "tracker".to_owned(),
            said: "Moved item w-1207-07.".to_owned(),
        };
        store
            .finish_deployment_hook_run(&deployment.id, &said, NOW + 601)
            .unwrap();
        store
            .finish_deployment_hook_run(&deployment.id, &said, NOW + 602)
            .unwrap();
        assert_eq!(notes(&store, task).len(), 1);
    }
}
