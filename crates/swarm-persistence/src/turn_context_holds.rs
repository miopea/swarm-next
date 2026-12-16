//! Task messages the engine holds for a busy worker's next tool batch, and the
//! held messages a heads-up has named (ADR 0305).
//!
//! A hold is one text the engine keeps for one session until the worker's own
//! after-batch hook takes it or the API withdraws it. Its id is the claim id
//! of the messages it carries in full: those stay `dispatching` under that
//! claim while the engine holds them, which also keeps every other message to
//! that session unclaimed until the hold settles. A hold may also name, in one
//! line each, messages held behind the worker's other Active task; those stay
//! queued and are typed at the break.

use std::str::FromStr;

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::WorkerSessionId;

use crate::{TaskStore, TaskStoreError, insert_control_room_event};

pub(crate) fn migrate_turn_context_holds(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS turn_context_holds (
             -- The claim id of the messages it carries in full, or a fresh id
             -- for a hold that only names held messages.
             hold_id TEXT PRIMARY KEY,
             session_id TEXT NOT NULL,
             held_at INTEGER NOT NULL
         ) WITHOUT ROWID;
         CREATE UNIQUE INDEX IF NOT EXISTS turn_context_holds_one_per_session
             ON turn_context_holds(session_id);
         CREATE TABLE IF NOT EXISTS turn_context_heads_up (
             hold_id TEXT NOT NULL REFERENCES turn_context_holds(hold_id) ON DELETE CASCADE,
             message_id TEXT NOT NULL REFERENCES task_messages(id) ON DELETE CASCADE,
             PRIMARY KEY (hold_id, message_id)
         ) WITHOUT ROWID;",
    )?;
    // When the worker's hook took the message, beside `delivered_at`: a
    // message handed over mid-turn was never typed.
    crate::add_column_once(
        transaction,
        "task_message_deliveries",
        "handed_over_at",
        "INTEGER",
        version,
    )?;
    // When a heads-up naming this held message reached the worker. It is
    // named once.
    crate::add_column_once(
        transaction,
        "task_message_deliveries",
        "heads_up_at",
        "INTEGER",
        version,
    )
}

/// A hold the engine has, as the API recorded it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TurnContextHold {
    pub hold_id: String,
    pub session_id: WorkerSessionId,
}

/// How the engine said a hold ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TurnContextHoldEnd {
    /// The worker's hook took it at this second.
    Taken { at: i64 },
    /// Nobody took it, and the engine let it go: its messages may be typed.
    Withdrawn,
    /// The engine no longer knows it. Whether the worker read it is unknown.
    Unknown,
}

/// A message held behind its worker's other Active task, not yet named in a
/// heads-up, whose worker has a live session that holds nothing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HeadsUpCandidate {
    pub message_id: String,
    pub session_id: WorkerSessionId,
    pub task_id: String,
    pub task_title: String,
    /// `queen`, `operator`, `swarm` or `worker`.
    pub sender: String,
}

impl TaskStore {
    /// Whether `session_id` is a live Claude worker session that is not
    /// Queen's: the only sessions whose after-batch hook takes held text.
    ///
    /// # Errors
    /// Returns database errors.
    pub fn takes_turn_context(&self, session_id: WorkerSessionId) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        Ok(connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM worker_sessions session
                 JOIN worker_profiles profile ON profile.id = session.worker_id
                 WHERE session.session_id = ?1 AND session.ended_at IS NULL
                   AND profile.archived_at IS NULL AND profile.role != 'queen'
                   AND profile.provider = 'claude_code')",
            [session_id.to_string()],
            |row| row.get(0),
        )?)
    }

    /// Records that the engine now holds text for `session_id` under
    /// `hold_id`. Messages claimed under `hold_id` are carried in full and stay
    /// in flight; `heads_up` names held messages in one line each.
    ///
    /// # Errors
    /// Returns database errors, including a second hold for one session.
    pub fn record_turn_context_hold(
        &self,
        hold_id: &str,
        session_id: WorkerSessionId,
        heads_up: &[String],
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        tx.execute(
            "INSERT INTO turn_context_holds(hold_id, session_id, held_at) VALUES (?1, ?2, ?3)",
            params![hold_id, session_id.to_string(), now],
        )?;
        for message_id in heads_up {
            tx.execute(
                "INSERT OR IGNORE INTO turn_context_heads_up(hold_id, message_id) VALUES (?1, ?2)",
                params![hold_id, message_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Forgets a hold the engine refused, leaving its messages as they are.
    ///
    /// # Errors
    /// Returns database errors.
    pub fn forget_turn_context_hold(&self, hold_id: &str) -> Result<(), TaskStoreError> {
        self.connection()?.execute(
            "DELETE FROM turn_context_holds WHERE hold_id = ?1",
            [hold_id],
        )?;
        Ok(())
    }

    /// Every hold the API believes the engine has.
    ///
    /// # Errors
    /// Returns database errors and unreadable session ids.
    pub fn turn_context_holds(&self) -> Result<Vec<TurnContextHold>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT hold_id, session_id FROM turn_context_holds ORDER BY held_at, hold_id",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(hold_id, session)| {
                Ok(TurnContextHold {
                    hold_id,
                    session_id: WorkerSessionId::from_str(&session)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?,
                })
            })
            .collect()
    }

    /// Ends a hold as the engine said it ended. Taken: its messages are
    /// delivered, handed over at that second, and the messages it named are
    /// named. Withdrawn: its messages are queued again, to be typed. Unknown:
    /// they are uncertain, and the recovery for a write whose arrival could not
    /// be confirmed decides them (ADR 0173). Returns whether the hold existed.
    ///
    /// A message that changed while held, read in its history or cancelled
    /// with its task, is left as it is.
    ///
    /// # Errors
    /// Returns database errors without a partial settlement.
    pub fn settle_turn_context_hold(
        &self,
        hold_id: &str,
        end: TurnContextHoldEnd,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let Some(session) = tx
            .query_row(
                "SELECT session_id FROM turn_context_holds WHERE hold_id = ?1",
                [hold_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        else {
            return Ok(false);
        };
        match end {
            TurnContextHoldEnd::Taken { at } => {
                tx.execute(
                    "UPDATE task_messages SET delivered_at = ?3, delivered_session_id = ?2
                     WHERE delivered_at IS NULL AND id IN (
                         SELECT message_id FROM task_message_deliveries
                         WHERE claim_id = ?1 AND session_id = ?2 AND state = 'dispatching')",
                    params![hold_id, session, at],
                )?;
                tx.execute(
                    "UPDATE task_message_deliveries
                     SET state = 'delivered', updated_at = ?3, handed_over_at = ?4
                     WHERE claim_id = ?1 AND session_id = ?2 AND state = 'dispatching'",
                    params![hold_id, session, now, at],
                )?;
                tx.execute(
                    "UPDATE task_message_deliveries SET heads_up_at = ?2
                     WHERE heads_up_at IS NULL AND message_id IN (
                         SELECT message_id FROM turn_context_heads_up WHERE hold_id = ?1)",
                    params![hold_id, at],
                )?;
            }
            TurnContextHoldEnd::Withdrawn => {
                tx.execute(
                    "UPDATE task_message_deliveries
                     SET state = CASE WHEN superseded = 1 THEN 'cancelled' ELSE 'queued' END,
                         updated_at = ?3
                     WHERE claim_id = ?1 AND session_id = ?2 AND state = 'dispatching'",
                    params![hold_id, session, now],
                )?;
            }
            TurnContextHoldEnd::Unknown => {
                tx.execute(
                    "UPDATE task_message_deliveries SET state = 'uncertain', updated_at = ?3
                     WHERE claim_id = ?1 AND session_id = ?2 AND state = 'dispatching'",
                    params![hold_id, session, now],
                )?;
            }
        }
        tx.execute(
            "DELETE FROM turn_context_holds WHERE hold_id = ?1",
            [hold_id],
        )?;
        insert_control_room_event(&tx, swarm_domain::ControlRoomEventKind::TasksChanged)?;
        tx.commit()?;
        Ok(true)
    }

    /// Messages a heads-up may name now: each held behind its worker's other
    /// Active task (ADR 0067), not named before, to a worker whose live session
    /// holds nothing. Oldest first.
    ///
    /// # Errors
    /// Returns database errors and unreadable session ids.
    pub fn heads_up_candidates(&self) -> Result<Vec<HeadsUpCandidate>, TaskStoreError> {
        let connection = self.connection()?;
        let sql = format!(
            "SELECT m.id, session.session_id, m.task_id, task.title, m.sender
             FROM task_messages m
             JOIN task_message_deliveries delivery ON delivery.message_id = m.id
             JOIN tasks task ON task.id = m.task_id AND task.removed_at IS NULL
             JOIN worker_profiles recipient ON m.recipient = 'worker'
                  AND recipient.id = m.recipient_worker_id AND recipient.role != 'queen'
                  AND recipient.archived_at IS NULL AND recipient.provider = 'claude_code'
             JOIN worker_sessions session
                  ON session.worker_id = recipient.id AND session.ended_at IS NULL
             WHERE m.delivered_at IS NULL AND delivery.state = 'queued'
               AND delivery.superseded = 0 AND delivery.heads_up_at IS NULL
               AND {held_behind} IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM turn_context_heads_up named
                               WHERE named.message_id = m.id)
               AND NOT EXISTS (SELECT 1 FROM turn_context_holds live
                               WHERE live.session_id = session.session_id)
             ORDER BY m.created_at, m.id",
            held_behind = crate::messages::held_behind_active_task!("id"),
        );
        let mut statement = connection.prepare(&sql)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(message_id, session, task_id, task_title, sender)| {
                Ok(HeadsUpCandidate {
                    message_id,
                    session_id: WorkerSessionId::from_str(&session)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?,
                    task_id,
                    task_title,
                    sender,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{ProviderKind, TaskId, TaskState, WorkerId};

    use super::*;
    use crate::MessageEnd;

    struct Fixture {
        store: TaskStore,
        worker: WorkerId,
        session: WorkerSessionId,
        /// Active: a message about it goes to the worker in full.
        active: TaskId,
        /// Assigned and waiting: a message about it is held behind `active`.
        waiting: TaskId,
    }

    fn fixture() -> Fixture {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap()
            .id;
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker, session).unwrap();
        let task = |title: &str| {
            let task = store.create_task(title, "/workspace").unwrap().id;
            store.transition_task(task, TaskState::Ready).unwrap();
            store.assign_task_to_worker(task, worker).unwrap();
            task
        };
        let (active, waiting) = (task("Build"), task("Later"));
        store.transition_task(active, TaskState::Active).unwrap();
        Fixture {
            store,
            worker,
            session,
            active,
            waiting,
        }
    }

    impl Fixture {
        fn send(&self, task: TaskId) -> String {
            self.store
                .send_task_message(
                    task,
                    MessageEnd::queen(),
                    MessageEnd::worker(self.worker),
                    "Go on #12",
                    10,
                )
                .unwrap()
                .id
        }

        /// The state, `delivered_at`, `handed_over_at` and `heads_up_at`.
        fn delivery(&self, message: &str) -> (String, Option<i64>, Option<i64>, Option<i64>) {
            self.store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT d.state, m.delivered_at, d.handed_over_at, d.heads_up_at
                     FROM task_message_deliveries d JOIN task_messages m ON m.id = d.message_id
                     WHERE d.message_id = ?1",
                    [message],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .unwrap()
        }

        /// Claims the one claimable message and holds it, naming `heads_up`.
        fn hold(&self, heads_up: &[String]) -> String {
            let claims = self.store.claim_task_messages(20).unwrap();
            assert_eq!(claims.len(), 1, "only the Active task's message is claimed");
            let hold_id = claims[0].claim_id.clone();
            self.store
                .record_turn_context_hold(&hold_id, self.session, heads_up, 21)
                .unwrap();
            hold_id
        }
    }

    /// The worker's hook took it: the message is delivered, at the moment it
    /// was taken and never typed, and the held message it named is named once
    /// and still waits to be typed at the break.
    #[test]
    fn a_taken_hold_delivers_its_messages_and_names_its_heads_up_once() {
        let fixture = fixture();
        let now = fixture.send(fixture.active);
        let later = fixture.send(fixture.waiting);
        let candidates = fixture.store.heads_up_candidates().unwrap();
        assert_eq!(
            candidates
                .iter()
                .map(|candidate| (candidate.message_id.as_str(), candidate.session_id))
                .collect::<Vec<_>>(),
            [(later.as_str(), fixture.session)]
        );
        let hold_id = fixture.hold(std::slice::from_ref(&later));
        assert!(
            fixture.store.heads_up_candidates().unwrap().is_empty(),
            "a session holding text is not handed a second"
        );
        assert_eq!(
            fixture.store.recover_task_message_claims(22).unwrap(),
            0,
            "a restart leaves the engine's hold to the next pass"
        );
        assert_eq!(fixture.delivery(&now).0, "dispatching");

        assert!(
            fixture
                .store
                .settle_turn_context_hold(&hold_id, TurnContextHoldEnd::Taken { at: 30 }, 31)
                .unwrap()
        );
        assert_eq!(
            fixture.delivery(&now),
            ("delivered".into(), Some(30), Some(30), None)
        );
        assert_eq!(
            fixture.delivery(&later),
            ("queued".into(), None, None, Some(30))
        );
        assert!(fixture.store.turn_context_holds().unwrap().is_empty());
        assert!(
            fixture.store.heads_up_candidates().unwrap().is_empty(),
            "named once"
        );
        assert!(
            !fixture
                .store
                .settle_turn_context_hold(&hold_id, TurnContextHoldEnd::Withdrawn, 32)
                .unwrap(),
            "a hold settles once"
        );
    }

    /// Nobody took it: withdrawn, the message is queued to be typed and the
    /// held one is not counted as named. Unknown: the message is uncertain,
    /// for the recovery of a write nobody could confirm.
    #[test]
    fn a_withdrawn_hold_queues_again_and_an_unknown_one_is_uncertain() {
        let fixture = fixture();
        let now = fixture.send(fixture.active);
        let later = fixture.send(fixture.waiting);
        let hold_id = fixture.hold(std::slice::from_ref(&later));
        assert_eq!(
            fixture.store.turn_context_holds().unwrap(),
            [TurnContextHold {
                hold_id: hold_id.clone(),
                session_id: fixture.session
            }]
        );
        assert!(
            fixture
                .store
                .settle_turn_context_hold(&hold_id, TurnContextHoldEnd::Withdrawn, 31)
                .unwrap()
        );
        assert_eq!(fixture.delivery(&now), ("queued".into(), None, None, None));
        assert_eq!(
            fixture.delivery(&later),
            ("queued".into(), None, None, None)
        );
        assert_eq!(fixture.store.heads_up_candidates().unwrap().len(), 1);

        let hold_id = fixture.hold(&[]);
        assert!(
            fixture
                .store
                .settle_turn_context_hold(&hold_id, TurnContextHoldEnd::Unknown, 41)
                .unwrap()
        );
        assert_eq!(fixture.delivery(&now).0, "uncertain");
    }

    /// The after-batch hook that takes held text is Claude's, and Queen's
    /// deliveries are left as they were.
    #[test]
    fn only_a_live_claude_worker_takes_held_text() {
        let fixture = fixture();
        assert!(fixture.store.takes_turn_context(fixture.session).unwrap());
        let queen = fixture.store.ensure_queen("/workspace").unwrap().id;
        let codex = fixture
            .store
            .create_worker("Fern", ProviderKind::Codex, "/workspace", false, 2)
            .unwrap()
            .id;
        for worker in [queen, codex] {
            let session = WorkerSessionId::new();
            fixture.store.bind_worker_session(worker, session).unwrap();
            assert!(!fixture.store.takes_turn_context(session).unwrap());
        }
        assert!(
            !fixture
                .store
                .takes_turn_context(WorkerSessionId::new())
                .unwrap(),
            "nor a session that is not live"
        );
    }
}
