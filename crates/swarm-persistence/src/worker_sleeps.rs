//! Workers Queen or the operator put to sleep, which stay asleep until one of
//! them wakes them (ADR 0295).
//!
//! A sleep is recorded before the session ends. While the worker still runs it
//! is being stood down: Swarm hands it no shared work, and stands it down once
//! nothing it started is still open. Once its session has ended it is asleep,
//! and no wake Swarm makes on its own starts it: not a message that has
//! waited, not a card's answer, not an older wake for its work. Queen's start,
//! the operator's Start, and Queen assigning it Ready work wake it, and end
//! the sleep.
//!
//! A worker with autostart on is never asleep this way. Autostart is the
//! operator's standing word that Swarm keeps it running, and it starts the
//! worker again by itself; a sleep that also held would stop it again on the
//! next pass, and the two would take turns. So no sleep is recorded for one,
//! and a sleep left from before autostart was turned on counts for nothing.

use rusqlite::{OptionalExtension as _, Transaction, params};
use serde::Serialize;
use swarm_domain::{ControlRoomEventKind, WorkerId, WorkerSessionId};

use crate::shared_tasks::parse_worker_id;
use crate::{TaskStore, TaskStoreError, insert_control_room_event};

/// The longest reason a sleep keeps, in bytes. Queen's tool takes 500
/// characters, which is at most 2,000 bytes.
const MAX_SLEEP_REASON_BYTES: usize = 2048;

/// Whether the worker `$worker` names has not been put to sleep.
macro_rules! not_put_to_sleep {
    ($worker:literal) => {
        concat!(
            "NOT EXISTS (SELECT 1 FROM worker_sleeps sleep
                 JOIN worker_profiles slept ON slept.id = sleep.worker_id AND slept.autostart = 0
                 WHERE sleep.worker_id = ",
            $worker,
            ")"
        )
    };
}
pub(crate) use not_put_to_sleep;

/// Whether the operator put the worker `$worker` names to sleep, and it is
/// asleep still. A sleep of Queen's is not one: she may end her own.
macro_rules! asleep_by_operator {
    ($worker:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM worker_sleeps sleep
                 JOIN worker_profiles slept ON slept.id = sleep.worker_id AND slept.autostart = 0
                 WHERE sleep.put_by = 'operator' AND sleep.worker_id = ",
            $worker,
            ")"
        )
    };
}
pub(crate) use asleep_by_operator;

/// Who put a worker to sleep.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepBy {
    Queen,
    Operator,
}

impl SleepBy {
    const fn stored(self) -> &'static str {
        match self {
            Self::Queen => "queen",
            Self::Operator => "operator",
        }
    }

    fn from_stored(value: &str) -> Result<Self, TaskStoreError> {
        match value {
            "queen" => Ok(Self::Queen),
            "operator" => Ok(Self::Operator),
            _ => Err(TaskStoreError::IntegrityFailure(format!(
                "a worker sleep names an unknown sleeper: {value}"
            ))),
        }
    }

    /// Who it was, as a sentence says it.
    #[must_use]
    pub const fn who(self) -> &'static str {
        match self {
            Self::Queen => "Queen",
            Self::Operator => "the operator",
        }
    }
}

/// A worker put to sleep.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct WorkerSleep {
    pub worker_id: WorkerId,
    pub worker_name: String,
    pub by: SleepBy,
    /// Why, in the sleeper's words. The operator's Stop button gives none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When it was put to sleep, in unix seconds.
    pub since: i64,
    /// It still runs: it stands down once nothing it started is open.
    pub standing_down: bool,
    /// Messages addressed to it that have not reached it.
    pub waiting_messages: i64,
}

impl WorkerSleep {
    /// Why Swarm does not wake it, as a held wake says it.
    #[must_use]
    pub fn held_because(&self) -> String {
        let reason = self
            .reason
            .as_deref()
            .map_or_else(String::new, |reason| format!(": {reason}"));
        format!(
            "{} is asleep. {} put it to sleep at {}{reason}. Swarm does not wake it on its own; Queen's start, the operator's Start, or Queen assigning it Ready work wakes it",
            self.worker_name,
            capitalised(self.by.who()),
            utc_minute(self.since),
        )
    }
}

/// A worker being stood down that has nothing open, so its session can end.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DueStandDown {
    pub worker_id: WorkerId,
    pub worker_name: String,
    pub session_id: WorkerSessionId,
    pub by: SleepBy,
    pub reason: Option<String>,
}

pub(crate) fn migrate_worker_sleeps(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS worker_sleeps (
             worker_id TEXT PRIMARY KEY REFERENCES worker_profiles(id) ON DELETE CASCADE,
             put_by TEXT NOT NULL CHECK (put_by IN ('queen', 'operator')),
             reason TEXT CHECK (reason IS NULL
                 OR length(CAST(reason AS BLOB)) BETWEEN 1 AND {MAX_SLEEP_REASON_BYTES}),
             recorded_at INTEGER NOT NULL
         ) WITHOUT ROWID;"
    ))?;
    transaction.pragma_update(None, "user_version", version)
}

/// Ends `worker`'s sleep, inside a caller's transaction. Whether it had one.
pub(crate) fn end_sleep_within(
    transaction: &Transaction<'_>,
    worker: WorkerId,
) -> Result<bool, TaskStoreError> {
    let ended = transaction.execute(
        "DELETE FROM worker_sleeps WHERE worker_id = ?1",
        [worker.to_string()],
    )? == 1;
    if ended {
        insert_control_room_event(transaction, ControlRoomEventKind::WorkersChanged)?;
    }
    Ok(ended)
}

/// The sleeps, with what each worker is doing now.
const SLEEPS: &str = "SELECT sleep.worker_id, profile.name, sleep.put_by, sleep.reason,
            sleep.recorded_at,
            EXISTS(SELECT 1 FROM worker_sessions live
                   WHERE live.worker_id = sleep.worker_id AND live.ended_at IS NULL),
            (SELECT COUNT(*) FROM task_messages message
             JOIN task_message_deliveries delivery ON delivery.message_id = message.id
             WHERE message.recipient_worker_id = sleep.worker_id
               AND message.delivered_at IS NULL
               AND delivery.state IN ('queued', 'dispatching') AND delivery.superseded = 0)
     FROM worker_sleeps sleep
     JOIN worker_profiles profile ON profile.id = sleep.worker_id AND profile.autostart = 0";

fn sleep_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(String, WorkerSleepRow)> {
    Ok((
        row.get(0)?,
        WorkerSleepRow {
            worker_name: row.get(1)?,
            by: row.get(2)?,
            reason: row.get(3)?,
            since: row.get(4)?,
            standing_down: row.get(5)?,
            waiting_messages: row.get(6)?,
        },
    ))
}

struct WorkerSleepRow {
    worker_name: String,
    by: String,
    reason: Option<String>,
    since: i64,
    standing_down: bool,
    waiting_messages: i64,
}

impl WorkerSleepRow {
    fn into_sleep(self, worker: &str) -> Result<WorkerSleep, TaskStoreError> {
        Ok(WorkerSleep {
            worker_id: parse_worker_id(worker)?,
            worker_name: self.worker_name,
            by: SleepBy::from_stored(&self.by)?,
            reason: self.reason,
            since: self.since,
            standing_down: self.standing_down,
            waiting_messages: self.waiting_messages,
        })
    }
}

impl TaskStore {
    /// Records that Queen or the operator put `worker` to sleep, before its
    /// session ends. A second sleep replaces the first: the latest reason is
    /// the one a reader is told. Whether it was recorded: a worker with
    /// autostart on is not put to sleep, because Swarm keeps it running.
    ///
    /// # Errors
    /// Returns persistence errors, or a refusal for an empty or over-long
    /// reason.
    pub fn put_worker_to_sleep(
        &self,
        worker: WorkerId,
        by: SleepBy,
        reason: Option<&str>,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let reason = reason.map(str::trim);
        if reason.is_some_and(|reason| reason.is_empty() || reason.len() > MAX_SLEEP_REASON_BYTES) {
            return Err(TaskStoreError::IntegrityFailure(format!(
                "a sleep's reason is 1 to {MAX_SLEEP_REASON_BYTES} bytes"
            )));
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let recorded = transaction.execute(
            "INSERT INTO worker_sleeps (worker_id, put_by, reason, recorded_at)
             SELECT id, ?2, ?3, ?4 FROM worker_profiles WHERE id = ?1 AND autostart = 0
             ON CONFLICT(worker_id) DO UPDATE SET put_by = excluded.put_by,
                 reason = excluded.reason, recorded_at = excluded.recorded_at",
            params![worker.to_string(), by.stored(), reason, now],
        )? == 1;
        if recorded {
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(recorded)
    }

    /// Ends `worker`'s sleep, because Queen or the operator woke it. Whether
    /// it had one.
    ///
    /// # Errors
    /// Returns persistence errors.
    pub fn end_worker_sleep(&self, worker: WorkerId) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let ended = end_sleep_within(&transaction, worker)?;
        transaction.commit()?;
        Ok(ended)
    }

    /// `worker`'s sleep, if it has one.
    ///
    /// # Errors
    /// Returns persistence errors.
    pub fn worker_sleep(&self, worker: WorkerId) -> Result<Option<WorkerSleep>, TaskStoreError> {
        let connection = self.connection()?;
        let row = connection
            .query_row(
                &format!("{SLEEPS} WHERE sleep.worker_id = ?1"),
                [worker.to_string()],
                sleep_from_row,
            )
            .optional()?;
        row.map(|(id, row)| row.into_sleep(&id)).transpose()
    }

    /// Every worker put to sleep, longest asleep first.
    ///
    /// # Errors
    /// Returns persistence errors.
    pub fn worker_sleeps(&self) -> Result<Vec<WorkerSleep>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(&format!(
            "{SLEEPS} ORDER BY sleep.recorded_at, sleep.worker_id"
        ))?;
        let rows = statement
            .query_map([], sleep_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(id, row)| row.into_sleep(&id))
            .collect()
    }

    /// The workers being stood down whose session can end now: each holds no
    /// Active task, nobody is in its terminal, and no command card its session
    /// filed is still waiting, granted for a task it has yet to hand in, or
    /// running. A card is the case that matters: ending the session withdraws
    /// a card still waiting, and Queen standing a worker down is usually "once
    /// this last job is done", which a card is often the last step of. A grant
    /// whose task was handed in without running it holds nothing, or the
    /// worker would never sleep.
    ///
    /// # Errors
    /// Returns persistence errors.
    pub fn stand_downs_due(&self, now: i64) -> Result<Vec<DueStandDown>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT sleep.worker_id, profile.name, live.session_id, sleep.put_by, sleep.reason
             FROM worker_sleeps sleep
             JOIN worker_profiles profile ON profile.id = sleep.worker_id
                 AND profile.archived_at IS NULL AND profile.autostart = 0
             JOIN worker_sessions live ON live.worker_id = sleep.worker_id
                 AND live.ended_at IS NULL
             WHERE NOT EXISTS (SELECT 1 FROM tasks own
                     WHERE own.assigned_worker_id = sleep.worker_id
                       AND own.removed_at IS NULL AND own.state = 'active')
               AND NOT EXISTS (SELECT 1 FROM worker_engagements engagement
                     WHERE engagement.worker_id = sleep.worker_id
                       AND engagement.expires_at > ?1)
               AND NOT EXISTS (SELECT 1 FROM decision_requests card
                     WHERE card.requested_session_id = live.session_id
                       AND card.state = 'pending' AND card.requested_command IS NOT NULL)
               AND NOT EXISTS (SELECT 1 FROM decision_command_grants granted
                     JOIN tasks granted_for ON granted_for.id = granted.task_id
                     WHERE granted.session_id = live.session_id
                       AND granted.run_settled_at IS NULL
                       AND (granted.consumed_at IS NOT NULL
                            OR (granted_for.removed_at IS NULL
                                AND granted_for.state IN ('ready', 'active', 'blocked'))))
             ORDER BY sleep.recorded_at, sleep.worker_id",
        )?;
        let rows = statement
            .query_map([now], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(worker, worker_name, session, by, reason)| {
                Ok(DueStandDown {
                    worker_id: parse_worker_id(&worker)?,
                    worker_name,
                    session_id: session.parse().map_err(|_| {
                        TaskStoreError::IntegrityFailure("a live session id did not parse".into())
                    })?,
                    by: SleepBy::from_stored(&by)?,
                    reason,
                })
            })
            .collect()
    }
}

fn capitalised(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn utc_minute(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map_or_else(
        || at.to_string(),
        |at| at.format("%Y-%m-%d %H:%MZ").to_string(),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use swarm_domain::{
        DecisionRequestKind, DecisionUrgency, ProviderKind, TaskActivityActor, TaskState,
        WorkerSessionId,
    };

    use super::SleepBy;
    use crate::{MessageEnd, NewDecisionRequest, TaskStore};

    const REPOSITORY: &str = "/projects/petal/.git";

    struct Petal {
        store: TaskStore,
        queen: TaskActivityActor,
        first: swarm_domain::WorkerProfile,
        second: swarm_domain::WorkerProfile,
    }

    /// Two workers, Queen, and nobody running. With `shared`, the two work
    /// in one repository and share its untouched work; without, each task is
    /// assigned as given.
    fn petal_of(shared: bool) -> Petal {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/projects/hive").unwrap();
        let mut workers = ["Petal", "Petal 2"]
            .into_iter()
            .zip(1..)
            .map(|(name, position)| {
                let worker = store
                    .create_worker(
                        name,
                        ProviderKind::ClaudeCode,
                        "/projects/petal",
                        false,
                        position,
                    )
                    .unwrap();
                if shared {
                    store
                        .set_worker_repository(worker.id, Some(REPOSITORY))
                        .unwrap();
                }
                worker
            });
        let (first, second) = (workers.next().unwrap(), workers.next().unwrap());
        Petal {
            queen: TaskActivityActor::worker(queen.id),
            store,
            first,
            second,
        }
    }

    fn petal() -> Petal {
        petal_of(true)
    }

    fn live(store: &TaskStore, worker: &swarm_domain::WorkerProfile) -> WorkerSessionId {
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        session
    }

    fn ready(store: &TaskStore, title: &str) -> swarm_domain::Task {
        let task = store.create_task(title, "/projects/petal").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        task
    }

    fn command_card(
        store: &TaskStore,
        worker: &swarm_domain::WorkerProfile,
        task: &swarm_domain::Task,
    ) {
        store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker.id,
                task_id: Some(task.id),
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Run the last step",
                summary: "One guarded write.",
                reason: "Auto mode refused it.",
                risk: "",
                evidence: "",
                suggested_action: "",
                allowed_actions: &[],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: Some("sh write.sh"),
                requested_script: None,
            })
            .unwrap();
    }

    fn due(store: &TaskStore) -> Vec<swarm_domain::WorkerId> {
        store
            .stand_downs_due(1)
            .unwrap()
            .into_iter()
            .map(|due| due.worker_id)
            .collect()
    }

    /// Queen standing a worker down while it is busy: from that moment the
    /// next shared task goes to the other worker of the repository, and to
    /// nobody when the other is not free (ADR 0295).
    #[test]
    fn a_worker_being_stood_down_is_handed_no_shared_work() {
        let petal = petal();
        let first = live(&petal.store, &petal.first);
        let second = live(&petal.store, &petal.second);
        let shared = ready(&petal.store, "Shared work");
        petal
            .store
            .route_task_as(shared.id, petal.first.id, None, &petal.queen)
            .unwrap();
        petal
            .store
            .put_worker_to_sleep(petal.first.id, SleepBy::Queen, Some("Standing down."), 1)
            .unwrap();

        let nobody_else = petal
            .store
            .settle_shared_work(1, &HashSet::from([first]))
            .unwrap();
        assert_eq!(
            nobody_else.handed_over,
            Vec::new(),
            "only the stood-down worker rests"
        );

        let pass = petal
            .store
            .settle_shared_work(1, &HashSet::from([first, second]))
            .unwrap();
        assert_eq!(
            pass.handed_over,
            vec![(shared.id, petal.second.id)],
            "the first in profile order would have had it"
        );
    }

    /// Done-when 3: a message that has waited wakes a worker that merely
    /// stopped, and not one Queen or the operator put to sleep.
    #[test]
    fn a_waiting_message_wakes_a_stopped_worker_and_not_one_put_to_sleep() {
        let petal = petal_of(false);
        for worker in [&petal.first, &petal.second] {
            let session = live(&petal.store, worker);
            let task = ready(&petal.store, "Under review");
            petal
                .store
                .assign_task_to_worker(task.id, worker.id)
                .unwrap();
            petal
                .store
                .transition_task(task.id, TaskState::Active)
                .unwrap();
            petal
                .store
                .transition_task(task.id, TaskState::Review)
                .unwrap();
            petal
                .store
                .send_task_message(
                    task.id,
                    MessageEnd::queen(),
                    MessageEnd::worker(worker.id),
                    "Which SHA?",
                    10,
                )
                .unwrap();
            petal.store.release_worker_session(session).unwrap();
        }
        assert!(
            petal
                .store
                .put_worker_to_sleep(petal.second.id, SleepBy::Operator, None, 5)
                .unwrap()
        );

        assert_eq!(
            petal
                .store
                .workers_owed_a_waiting_delivery(10_000, 600)
                .unwrap(),
            vec![petal.first.id],
        );
        let sleep = petal.store.worker_sleep(petal.second.id).unwrap().unwrap();
        assert_eq!(sleep.waiting_messages, 1, "what waits for it is told");
        assert!(!sleep.standing_down);
        assert!(
            sleep
                .held_because()
                .starts_with("Petal 2 is asleep. The operator put it to sleep at "),
            "{}",
            sleep.held_because()
        );
    }

    /// Queen assigning Ready work to a sleeping worker is her waking it: the
    /// wake is queued and the sleep ends.
    #[test]
    fn queen_assigning_ready_work_to_a_worker_put_to_sleep_wakes_it() {
        let petal = petal_of(false);
        petal
            .store
            .put_worker_to_sleep(petal.first.id, SleepBy::Queen, Some("Nothing to do."), 1)
            .unwrap();
        let task = petal
            .store
            .create_task("Own work", "/projects/petal")
            .unwrap();
        petal
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        petal
            .store
            .assign_task_to_worker_as(task.id, petal.first.id, &petal.queen)
            .unwrap();

        assert!(
            petal.store.worker_sleep(petal.first.id).unwrap().is_none(),
            "the sleep ended with Queen's wake"
        );
        assert!(
            petal
                .store
                .workers_being_woken()
                .unwrap()
                .contains_key(&petal.first.id)
        );
    }

    /// A stand-down waits for the worker's Active task, and then for a
    /// command card its session filed, and comes due once both are done.
    #[test]
    fn a_stand_down_comes_due_once_nothing_the_worker_started_is_open() {
        let petal = petal_of(false);
        live(&petal.store, &petal.first);
        let task = ready(&petal.store, "Last job");
        petal
            .store
            .assign_task_to_worker(task.id, petal.first.id)
            .unwrap();
        petal
            .store
            .transition_task(task.id, TaskState::Active)
            .unwrap();
        petal
            .store
            .put_worker_to_sleep(
                petal.first.id,
                SleepBy::Queen,
                Some("Finish, then sleep."),
                1,
            )
            .unwrap();
        assert!(
            petal
                .store
                .worker_sleep(petal.first.id)
                .unwrap()
                .unwrap()
                .standing_down
        );
        assert_eq!(due(&petal.store), Vec::new(), "it still holds Active work");

        command_card(&petal.store, &petal.first, &task);
        petal
            .store
            .transition_task(task.id, TaskState::Blocked)
            .unwrap();
        assert_eq!(due(&petal.store), Vec::new(), "its card still waits");

        let card = petal.store.list_decision_requests().unwrap().remove(0);
        petal
            .store
            .resolve_decision_request(card.id, crate::GRANT_COMMAND_ACTION, "", "inbox")
            .unwrap();
        petal
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        assert_eq!(
            due(&petal.store),
            Vec::new(),
            "its granted card has not run"
        );

        petal
            .store
            .transition_task(task.id, TaskState::Active)
            .unwrap();
        petal
            .store
            .transition_task(task.id, TaskState::Review)
            .unwrap();
        assert_eq!(
            due(&petal.store),
            vec![petal.first.id],
            "handed in without running it, the grant holds nothing"
        );
    }

    /// Autostart is the operator's word that Swarm keeps a worker running, so
    /// no sleep is recorded for one, and a sleep left from before it was
    /// turned on holds nothing.
    #[test]
    fn a_worker_with_autostart_on_is_not_put_to_sleep() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Keeper",
                ProviderKind::ClaudeCode,
                "/projects/keeper",
                true,
                1,
            )
            .unwrap();
        assert!(
            !store
                .put_worker_to_sleep(worker.id, SleepBy::Operator, None, 1)
                .unwrap()
        );
        assert!(store.worker_sleep(worker.id).unwrap().is_none());
    }
}
