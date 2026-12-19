//! Which workers are spare, the operator's limits for them, and the wakes
//! Swarm holds (ADR 0250).
//!
//! A repository's oldest worker is its main worker. Every later worker of the
//! same repository is spare. Whether a spare worker may be woken is the
//! domain's rule ([`swarm_domain::spare_wake`]); this reads the facts it
//! needs, and records the wakes it held where Queen and the operator see them.

use std::str::FromStr;

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{
    ControlRoomEventKind, OperatorOrderId, SpareWorkerFacts, SpareWorkerLimits, WorkerId,
};

use crate::shared_tasks::{parse_worker_id, ready_since, sharer};
use crate::{TaskStore, TaskStoreError, insert_control_room_event};

/// The refusal a held spare wake records, one per waiting task.
pub const REFUSAL_SPARE_WAKE_HELD: &str = "spare_wake_held";

/// How many spare workers one read returns. A Hive has a handful; more than
/// this is a roster Swarm should not be deciding over blind.
const MAX_SPARE_WORKERS: usize = 256;

/// How many held wakes one pass records.
const MAX_HELD_WAKES_RECORDED: i64 = 32;

/// An order's kind, the operator's limits, and nothing else: which worker is
/// spare is read from the roster each time, so it follows the roster.
pub(crate) fn migrate_spare_workers(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    crate::operator_orders::migrate_order_kinds(transaction, version)?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS spare_worker_settings (
             singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
             run_below_percent INTEGER NOT NULL CHECK (run_below_percent BETWEEN 1 AND 100),
             stand_down_above_percent INTEGER NOT NULL
                 CHECK (stand_down_above_percent BETWEEN 1 AND 100),
             updated_at INTEGER NOT NULL,
             CHECK (run_below_percent <= stand_down_above_percent)
         );",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// The spare workers Swarm would refuse to wake, as the last supervisor pass
/// decided with the domain's own rule (ADR 0273). The rule needs the plan's
/// usage, which only the API holds, so whose a queue is can be read in SQL only
/// from what that rule last said. Every pass replaces the list whole, so a
/// worker that left the roster leaves it too.
pub(crate) fn migrate_held_spare_workers(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS held_spare_workers (
             worker_id TEXT PRIMARY KEY
         ) WITHOUT ROWID;",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Whether the live worker profile aliased `$worker` is spare: it counts
/// towards its repository's workers and an older one does too. The oldest,
/// by when it was made and then its id, is the main worker.
macro_rules! spare {
    ($worker:literal) => {
        concat!(
            "(",
            $crate::shared_tasks::sharer!($worker),
            " AND EXISTS (SELECT 1 FROM worker_profiles elder
                 WHERE elder.repository = ",
            $worker,
            ".repository AND ",
            $crate::shared_tasks::sharer!("elder"),
            " AND (elder.created_at < ",
            $worker,
            ".created_at OR (elder.created_at = ",
            $worker,
            ".created_at AND elder.id < ",
            $worker,
            ".id))))"
        )
    };
}
pub(crate) use spare;

/// The id of the main worker of the repository of the worker profile aliased
/// `$worker`: the oldest that counts towards it.
macro_rules! main_of {
    ($worker:literal) => {
        concat!(
            "(SELECT main.id FROM worker_profiles main
               WHERE main.repository = ",
            $worker,
            ".repository AND ",
            $crate::shared_tasks::sharer!("main"),
            " ORDER BY main.created_at, main.id LIMIT 1)"
        )
    };
}
pub(crate) use main_of;

/// The facts the domain rule reads for the spare worker aliased `worker`, as
/// columns: its main worker's name, the oldest "no spare workers" order in
/// force at `?1`, and when its queue head became Ready.
const FACTS: &str = concat!(
    "(SELECT main.name FROM worker_profiles main
       WHERE main.repository = worker.repository AND ",
    sharer!("main"),
    " ORDER BY main.created_at, main.id LIMIT 1),
     (SELECT o.id FROM operator_orders o
       WHERE o.kind = 'no_spare_workers' AND o.lifted_at IS NULL
         AND (o.ends_at IS NULL OR o.ends_at > ?1)
       ORDER BY o.recorded_at, o.id LIMIT 1),
     (SELECT MIN(",
    ready_since!("head"),
    ") FROM tasks head
       WHERE head.shared_repository = worker.repository
         AND head.state = 'ready' AND head.removed_at IS NULL)"
);

/// A spare worker, and what decides whether it may be woken.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpareWorker {
    pub worker_id: WorkerId,
    pub name: String,
    pub facts: SpareWorkerFacts,
    /// Whether it has a live session.
    pub running: bool,
    /// Whether it holds Active work or a check to read, which no stand-down
    /// interrupts.
    pub holds_active: bool,
}

type SpareRow = (
    String,
    String,
    String,
    Option<String>,
    Option<i64>,
    bool,
    bool,
);

fn read_spare(row: &rusqlite::Row<'_>) -> rusqlite::Result<SpareRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
    ))
}

fn spare_from_row(
    (id, name, main_worker, order, head_ready_since, running, holds_active): SpareRow,
) -> Result<SpareWorker, TaskStoreError> {
    Ok(SpareWorker {
        worker_id: parse_worker_id(&id)?,
        name,
        facts: SpareWorkerFacts {
            main_worker,
            order: order
                .map(|id| {
                    OperatorOrderId::from_str(&id).map_err(|_| {
                        TaskStoreError::IntegrityFailure("a stored order id is invalid".into())
                    })
                })
                .transpose()?,
            head_ready_since,
        },
        running,
        holds_active,
    })
}

/// Every spare worker at `now`, or only `worker` if it is one.
fn spare_workers_at(
    connection: &rusqlite::Connection,
    now: i64,
    worker: Option<WorkerId>,
) -> Result<Vec<SpareWorker>, TaskStoreError> {
    let mut statement = connection.prepare(&format!(
        "SELECT worker.id, worker.name, {FACTS},
                EXISTS (SELECT 1 FROM worker_sessions live
                        WHERE live.worker_id = worker.id AND live.ended_at IS NULL),
                EXISTS (SELECT 1 FROM tasks active
                        WHERE active.assigned_worker_id = worker.id
                          AND active.state = 'active' AND active.removed_at IS NULL)
                  OR {}
         FROM worker_profiles worker
         WHERE {} AND (?2 IS NULL OR worker.id = ?2)
         ORDER BY worker.created_at, worker.id LIMIT {}",
        crate::check_hand_outs::has_a_check!("worker.id"),
        spare!("worker"),
        MAX_SPARE_WORKERS + 1
    ))?;
    let rows = statement
        .query_map(params![now, worker.map(|id| id.to_string())], read_spare)?
        .collect::<Result<Vec<_>, _>>()?;
    if rows.len() > MAX_SPARE_WORKERS {
        return Err(TaskStoreError::IntegrityFailure(
            "more spare workers than Swarm decides over".into(),
        ));
    }
    rows.into_iter().map(spare_from_row).collect()
}

fn limits(connection: &rusqlite::Connection) -> Result<SpareWorkerLimits, TaskStoreError> {
    let stored = connection
        .query_row(
            "SELECT run_below_percent, stand_down_above_percent
             FROM spare_worker_settings WHERE singleton = 1",
            [],
            |row| Ok((row.get::<_, u8>(0)?, row.get::<_, u8>(1)?)),
        )
        .optional()?;
    match stored {
        None => Ok(SpareWorkerLimits::default()),
        Some((run, stand_down)) => SpareWorkerLimits::new(run, stand_down).map_err(|_| {
            TaskStoreError::IntegrityFailure("the stored spare worker limits are invalid".into())
        }),
    }
}

impl TaskStore {
    /// Every spare worker, oldest first.
    ///
    /// # Errors
    /// Returns persistence errors, and an integrity error past 256 spare
    /// workers.
    pub fn spare_workers(&self, now: i64) -> Result<Vec<SpareWorker>, TaskStoreError> {
        spare_workers_at(&*self.connection()?, now, None)
    }

    /// The worker, if it is spare; `None` for a main worker or any other.
    ///
    /// # Errors
    /// Returns persistence errors.
    pub fn spare_worker(
        &self,
        worker: WorkerId,
        now: i64,
    ) -> Result<Option<SpareWorker>, TaskStoreError> {
        Ok(spare_workers_at(&*self.connection()?, now, Some(worker))?
            .into_iter()
            .next())
    }

    /// The operator's limits: under the first a spare worker may be woken,
    /// above the second a resting one is stood down.
    ///
    /// # Errors
    /// Returns persistence errors.
    pub fn spare_worker_limits(&self) -> Result<SpareWorkerLimits, TaskStoreError> {
        limits(&*self.connection()?)
    }

    /// The operator setting the limits.
    ///
    /// # Errors
    /// Returns persistence errors.
    pub fn set_spare_worker_limits(
        &self,
        new: SpareWorkerLimits,
        now: i64,
    ) -> Result<SpareWorkerLimits, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if limits(&transaction)? != new {
            transaction.execute(
                "INSERT INTO spare_worker_settings
                     (singleton, run_below_percent, stand_down_above_percent, updated_at)
                 VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(singleton) DO UPDATE SET
                     run_below_percent = excluded.run_below_percent,
                     stand_down_above_percent = excluded.stand_down_above_percent,
                     updated_at = excluded.updated_at",
                params![new.run_below_percent, new.stand_down_above_percent, now],
            )?;
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(new)
    }

    /// Replaces the list of spare workers Swarm would refuse to wake, which
    /// decides whose a queue past its limit is (ADR 0273). Whether it changed;
    /// the boards and Queen's list are told only then.
    ///
    /// # Errors
    /// Returns persistence errors.
    pub fn set_held_spare_workers(&self, held: &[WorkerId]) -> Result<bool, TaskStoreError> {
        let held = held
            .iter()
            .map(ToString::to_string)
            .collect::<std::collections::BTreeSet<_>>();
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let stored = transaction
            .prepare("SELECT worker_id FROM held_spare_workers")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<std::collections::BTreeSet<String>, _>>()?;
        if stored == held {
            return Ok(false);
        }
        transaction.execute("DELETE FROM held_spare_workers", [])?;
        for worker in &held {
            transaction.execute(
                "INSERT INTO held_spare_workers (worker_id) VALUES (?1)",
                [worker],
            )?;
        }
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(true)
    }

    /// Records each wake held for a spare worker in `held`, with why, as one
    /// standing refusal per waiting task, and clears every held-wake refusal
    /// whose wake is no longer held. Nothing is left to age out: the pass that
    /// stops holding a wake says so.
    ///
    /// # Errors
    /// Returns persistence errors.
    pub fn reconcile_held_spare_wakes(
        &self,
        held: &[(WorkerId, String)],
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let workers = serde_json::to_string(
            &held
                .iter()
                .map(|(worker, _)| worker.to_string())
                .collect::<Vec<_>>(),
        )
        .map_err(|_| TaskStoreError::IntegrityFailure("held workers did not encode".into()))?;
        let waiting = {
            let connection = self.connection()?;
            let mut statement = connection.prepare(
                "SELECT action.task_id, action.worker_id FROM coordinator_actions action
                 WHERE action.kind = 'wake_assigned_worker' AND action.state = 'queued'
                   AND action.worker_id IN (SELECT value FROM json_each(?1))
                 ORDER BY action.created_at, action.id LIMIT ?2",
            )?;
            statement
                .query_map(params![workers, MAX_HELD_WAKES_RECORDED], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut subjects = Vec::with_capacity(waiting.len());
        for (task, worker) in waiting {
            let worker = parse_worker_id(&worker)?;
            let Some((_, reason)) = held.iter().find(|(held, _)| *held == worker) else {
                continue;
            };
            let subject = format!("wake:{task}");
            self.record_coordinator_refusal(
                REFUSAL_SPARE_WAKE_HELD,
                &subject,
                Some(worker),
                None,
                reason,
                now,
            )?;
            subjects.push(subject);
        }
        let subjects = serde_json::to_string(&subjects)
            .map_err(|_| TaskStoreError::IntegrityFailure("held wakes did not encode".into()))?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let cleared = transaction.execute(
            "UPDATE coordinator_refusals SET cleared_at = ?1
             WHERE kind = ?2 AND cleared_at IS NULL
               AND subject NOT IN (SELECT value FROM json_each(?3))",
            params![now, REFUSAL_SPARE_WAKE_HELD, subjects],
        )?;
        if cleared > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{OrderEnd, OrderKind, ProviderKind, TaskState, WorkerSessionId};

    use crate::TaskStore;

    const REPOSITORY: &str = "/projects/petal/.git";

    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    fn worker(store: &TaskStore, name: &str, position: i64) -> swarm_domain::WorkerProfile {
        let worker = store
            .create_worker(
                name,
                ProviderKind::ClaudeCode,
                "/projects/petal",
                false,
                position,
            )
            .unwrap();
        store
            .set_worker_repository(worker.id, Some(REPOSITORY))
            .unwrap();
        worker
    }

    #[test]
    fn the_oldest_worker_of_a_repository_is_main_and_every_later_one_is_spare() {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/projects/hive").unwrap();
        let main = worker(&store, "Petal", 1);
        let second = worker(&store, "Petal 2", 2);
        let third = worker(&store, "Petal 3", 3);
        let alone = store
            .create_worker("Fern", ProviderKind::ClaudeCode, "/projects/fern", false, 4)
            .unwrap();
        store
            .set_worker_repository(alone.id, Some("/projects/fern/.git"))
            .unwrap();
        let at = now(&store);

        let spare = store.spare_workers(at).unwrap();
        assert_eq!(
            spare
                .iter()
                .map(|worker| worker.worker_id)
                .collect::<Vec<_>>(),
            vec![second.id, third.id],
            "a worker alone on its repository, and the oldest of one, are main"
        );
        assert_eq!(spare[0].facts.main_worker, "Petal");
        assert_eq!(spare[0].facts.order, None);
        assert_eq!(spare[0].facts.head_ready_since, None, "nothing is queued");
        assert!(store.spare_worker(main.id, at).unwrap().is_none());
        assert!(store.spare_worker(alone.id, at).unwrap().is_none());

        // Archiving the main worker makes the next one main.
        store.archive_worker_profile(main.id).unwrap();
        let spare = store.spare_workers(at).unwrap();
        assert_eq!(
            spare
                .iter()
                .map(|worker| worker.worker_id)
                .collect::<Vec<_>>(),
            vec![third.id]
        );
        assert_eq!(spare[0].facts.main_worker, "Petal 2");
    }

    #[test]
    fn only_a_no_spare_workers_order_in_force_is_read_as_one() {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/projects/hive").unwrap();
        worker(&store, "Petal", 1);
        let spare = worker(&store, "Petal 2", 2);
        let at = now(&store);
        store
            .record_operator_order("Only main workers", OrderEnd::UntilLifted, None, at)
            .unwrap();
        let facts = |at| store.spare_worker(spare.id, at).unwrap().unwrap().facts;
        assert_eq!(facts(at).order, None, "words alone bind Queen, not Swarm");

        let order = store
            .record_operator_order(
                "No spare workers",
                OrderEnd::At { at: at + 60 },
                Some(OrderKind::NoSpareWorkers),
                at,
            )
            .unwrap();
        assert_eq!(facts(at).order, Some(order.id));
        assert_eq!(facts(at + 60).order, None, "an ended order binds nothing");
        store.lift_operator_order(order.id, at + 1).unwrap();
        assert_eq!(facts(at + 1).order, None, "a lifted one neither");
    }

    #[test]
    fn the_queue_head_is_the_shared_task_ready_longest() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/projects/hive").unwrap();
        let main = worker(&store, "Petal", 1);
        let spare = worker(&store, "Petal 2", 2);
        let at = now(&store);
        let mut shared = Vec::new();
        for (title, ready_at) in [("Older", at - 3 * 3_600), ("Newer", at - 60)] {
            let task = store.create_task(title, "/projects/petal").unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap();
            store
                .route_task_as(
                    task.id,
                    main.id,
                    None,
                    &swarm_domain::TaskActivityActor::worker(queen.id),
                )
                .unwrap();
            assert!(store.task_is_shared(task.id).unwrap());
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE task_activity SET occurred_at = ?2
                     WHERE task_id = ?1 AND to_state = 'ready'",
                    rusqlite::params![task.id.to_string(), ready_at],
                )
                .unwrap();
            shared.push(task.id);
        }
        let head = |store: &TaskStore| {
            store
                .spare_worker(spare.id, at)
                .unwrap()
                .unwrap()
                .facts
                .head_ready_since
        };
        assert_eq!(head(&store), Some(at - 3 * 3_600));

        // Taken off the queue, the next task heads it.
        let session = WorkerSessionId::new();
        store.bind_worker_session(main.id, session).unwrap();
        store.assign_task(shared[0], session).unwrap();
        assert_eq!(head(&store), Some(at - 60));
    }

    /// A held wake is passed over, not lost: the wake behind it is claimed,
    /// and the held one is still there once nothing holds it. Its refusal says
    /// why while it is held and is cleared by the pass that stops holding it.
    #[test]
    fn a_held_wake_never_stands_in_front_of_one_swarm_will_make_and_is_not_lost() {
        let store = TaskStore::in_memory().unwrap();
        let queen = swarm_domain::TaskActivityActor::worker(
            store.ensure_queen("/projects/hive").unwrap().id,
        );
        worker(&store, "Petal", 1);
        let spare = worker(&store, "Petal 2", 2);
        let fern = store
            .create_worker("Fern", ProviderKind::ClaudeCode, "/projects/fern", false, 3)
            .unwrap();
        let ready = |title: &str, workspace: &str| {
            let task = store.create_task(title, workspace).unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap()
        };
        let first = ready("Assigned first, to the spare worker", "/projects/petal");
        store
            .assign_task_to_worker_as(first.id, spare.id, &queen)
            .unwrap();
        let second = ready("Assigned second", "/projects/fern");
        store
            .assign_task_to_worker_as(second.id, fern.id, &queen)
            .unwrap();
        let at = now(&store);

        let claimed = store
            .claim_coordinator_worker_wakes(at, &[spare.id])
            .unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(
            claimed[0].task_id, second.id,
            "the held wake was passed over"
        );
        store
            .complete_coordinator_worker_wake(&claimed[0].action_id, at)
            .unwrap();
        assert!(
            store
                .claim_coordinator_worker_wakes(at, &[spare.id])
                .unwrap()
                .is_empty()
        );

        let held = |store: &TaskStore, at| {
            store
                .standing_coordinator_refusals(at, 0)
                .unwrap()
                .into_iter()
                .filter(|refusal| refusal.kind == super::REFUSAL_SPARE_WAKE_HELD)
                .map(|refusal| (refusal.subject, refusal.reason))
                .collect::<Vec<_>>()
        };
        store
            .reconcile_held_spare_wakes(&[(spare.id, "Held for a reason".to_owned())], at)
            .unwrap();
        assert_eq!(
            held(&store, at),
            vec![(format!("wake:{}", first.id), "Held for a reason".to_owned())]
        );
        store.reconcile_held_spare_wakes(&[], at + 1).unwrap();
        assert!(
            held(&store, at + 1).is_empty(),
            "no longer held, so cleared"
        );

        let claimed = store.claim_coordinator_worker_wakes(at + 1, &[]).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(
            claimed[0].task_id, first.id,
            "still queued, once nothing holds it"
        );
    }

    #[test]
    fn the_operators_limits_default_to_seventy_and_eighty_five_and_are_kept() {
        let store = TaskStore::in_memory().unwrap();
        let limits = store.spare_worker_limits().unwrap();
        assert_eq!(
            (limits.run_below_percent, limits.stand_down_above_percent),
            (70, 85)
        );
        let chosen = swarm_domain::SpareWorkerLimits::new(60, 90).unwrap();
        store.set_spare_worker_limits(chosen, 5).unwrap();
        assert_eq!(store.spare_worker_limits().unwrap(), chosen);
        // The table refuses what the domain refuses, whoever writes it.
        assert!(
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE spare_worker_settings SET run_below_percent = 95",
                    [],
                )
                .is_err()
        );
    }
}
