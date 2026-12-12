//! A message its reader has already read on the task is not typed to it again
//! (ADR 0271).
//!
//! A message waits until its recipient's terminal rests. A busy recipient reads
//! it sooner, in the task's history, and acts on it. Nothing recorded that, so
//! the same message was typed to it afterwards. In the week to 2026-12-12, 546
//! of the 4,017 messages typed to Queen were ones she had already read, and 111
//! of the 748 one-time approvals workers used were typed after the command had
//! run.

use rusqlite::params;
use swarm_domain::{ControlRoomEventKind, WorkerId, WorkerSessionId};

use crate::{
    REDELIVERED_AFTER_AN_UNCONFIRMED_WRITE, TaskStore, TaskStoreError, insert_control_room_event,
};

/// Kept on the delivery beside who read it and when, so a later reader can
/// tell a message that was read from one that was typed.
pub(crate) const READ_ON_THE_TASK: &str = "read in the task history";

impl TaskStore {
    /// Records messages that still waited as delivered to the session that has
    /// just read them, and says how many it recorded.
    ///
    /// Only the recipient's own read counts, in its running session. Only a
    /// message still queued is recorded. One being typed at this moment keeps
    /// its claim and its own outcome. So does a resend of a write whose arrival
    /// was never confirmed: that text may still stand unsent in the prompt, and
    /// the resend is what sends it (ADR 0173). A replaced message is not
    /// delivered by anything.
    ///
    /// # Errors
    /// Propagates persistence failures. Nothing is recorded then, and the
    /// messages are typed as before.
    pub fn deliver_messages_read_on_task(
        &self,
        reader: WorkerId,
        session: WorkerSessionId,
        message_ids: &[&str],
        now: i64,
    ) -> Result<usize, TaskStoreError> {
        if message_ids.is_empty() {
            return Ok(0);
        }
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let mut recorded = 0;
        for id in message_ids {
            let changed = tx.execute(
                "UPDATE task_message_deliveries
                 SET state = 'delivered', session_id = ?3, updated_at = ?4, resolution_reason = ?5
                 WHERE message_id = ?1 AND state = 'queued' AND superseded = 0
                   AND COALESCE(resolution_reason, '') <> ?6
                   AND EXISTS (SELECT 1 FROM task_messages m
                       JOIN worker_profiles reader ON reader.id = ?2 AND reader.archived_at IS NULL
                       JOIN worker_sessions s ON s.session_id = ?3 AND s.worker_id = reader.id
                         AND s.ended_at IS NULL
                       WHERE m.id = ?1 AND m.delivered_at IS NULL
                         AND ((m.recipient = 'worker' AND m.recipient_worker_id = reader.id)
                           OR (m.recipient = 'queen' AND reader.role = 'queen')))",
                params![
                    id,
                    reader.to_string(),
                    session.to_string(),
                    now,
                    READ_ON_THE_TASK,
                    REDELIVERED_AFTER_AN_UNCONFIRMED_WRITE,
                ],
            )?;
            if changed == 1 {
                tx.execute(
                    "UPDATE task_messages SET delivered_at = ?2, delivered_session_id = ?3
                     WHERE id = ?1 AND delivered_at IS NULL",
                    params![id, now, session.to_string()],
                )?;
                recorded += 1;
            }
        }
        if recorded > 0 {
            insert_control_room_event(&tx, ControlRoomEventKind::TasksChanged)?;
        }
        tx.commit()?;
        Ok(recorded)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        ProviderKind, TaskId, TaskState, WorkerId, WorkerMessagePurpose, WorkerSessionId,
    };

    use crate::{TaskMessageResult, TaskStore};

    struct Hive {
        store: TaskStore,
        queen: WorkerId,
        queen_session: WorkerSessionId,
        worker: WorkerId,
        session: WorkerSessionId,
        task: TaskId,
    }

    fn hive() -> Hive {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap().id;
        let queen_session = WorkerSessionId::new();
        store.bind_worker_session(queen, queen_session).unwrap();
        let (worker, session) = worker(&store, "Shop");
        let task = store
            .create_task("Sale page", "/workspace/shop")
            .unwrap()
            .id;
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task, worker).unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        Hive {
            store,
            queen,
            queen_session,
            worker,
            session,
            task,
        }
    }

    fn worker(store: &TaskStore, name: &str) -> (WorkerId, WorkerSessionId) {
        let id = store
            .create_worker(name, ProviderKind::ClaudeCode, "/workspace/shop", false, 1)
            .unwrap()
            .id;
        let session = WorkerSessionId::new();
        store.bind_worker_session(id, session).unwrap();
        (id, session)
    }

    impl Hive {
        fn ask(&self, body: &str, at: i64) -> String {
            self.store
                .send_queen_worker_message(
                    self.task,
                    self.worker,
                    WorkerMessagePurpose::AssignedTask,
                    body,
                    None,
                    at,
                )
                .unwrap()
                .id
        }

        fn read(&self, reader: WorkerId, session: WorkerSessionId, ids: &[&str]) -> usize {
            self.store
                .deliver_messages_read_on_task(reader, session, ids, 200)
                .unwrap()
        }

        fn typed(&self) -> Vec<String> {
            self.store
                .claim_task_messages(300)
                .unwrap()
                .into_iter()
                .map(|claim| claim.message.message_id)
                .collect()
        }
    }

    #[test]
    fn a_message_its_worker_read_on_the_task_is_not_typed_and_one_it_did_not_read_is() {
        let hive = hive();
        let read = hive.ask("Merge it.", 100);
        let unread = hive.ask("Then reload.", 101);

        assert_eq!(hive.read(hive.worker, hive.session, &[&read]), 1);
        assert_eq!(hive.typed(), [unread]);

        let kept = &hive.store.task_messages(hive.task).unwrap()[0];
        assert_eq!(kept.delivery_state, "delivered");
        assert_eq!(kept.delivered_at, Some(200));
        assert!(kept.reached_the_current_session);
        assert_eq!(
            hive.read(hive.worker, hive.session, &[&read]),
            0,
            "a second read records nothing new"
        );
    }

    #[test]
    fn queen_reading_a_workers_message_counts_too() {
        let hive = hive();
        let report = hive
            .store
            .message_queen_from_worker(hive.task, hive.worker, "Merged.", None, 100)
            .unwrap()
            .id;
        assert_eq!(
            hive.read(hive.worker, hive.session, &[&report]),
            0,
            "its own sender reading it delivers nothing"
        );
        assert_eq!(hive.read(hive.queen, hive.queen_session, &[&report]), 1);
        assert!(hive.typed().is_empty());
    }

    #[test]
    fn only_the_recipient_in_its_running_session_delivers_by_reading() {
        let hive = hive();
        let (other, other_session) = worker(&hive.store, "Depot");
        let waiting = hive.ask("Merge it.", 100);
        for (reader, session, why) in [
            (other, other_session, "another worker"),
            (hive.queen, hive.queen_session, "Queen, who sent it"),
            (
                hive.worker,
                WorkerSessionId::new(),
                "a session that is not open",
            ),
            (hive.worker, other_session, "another worker's session"),
        ] {
            assert_eq!(hive.read(reader, session, &[&waiting]), 0, "{why}");
        }
        assert_eq!(hive.typed(), [waiting]);
    }

    #[test]
    fn a_message_being_typed_or_sent_again_keeps_its_own_outcome() {
        let hive = hive();
        let typing = hive.ask("Merge it.", 100);
        let claim = hive.store.claim_task_messages(150).unwrap().remove(0);
        assert_eq!(hive.read(hive.worker, hive.session, &[&typing]), 0);
        assert!(
            hive.store
                .finish_task_message(&claim, TaskMessageResult::Deferred, 160)
                .unwrap(),
            "the claim is still the delivery's own"
        );

        let mark = |change: &str| {
            let sql = format!(
                "UPDATE task_message_deliveries SET {change} WHERE message_id = '{typing}'"
            );
            hive.store.connection().unwrap().execute(&sql, []).unwrap();
        };
        mark("superseded = 1");
        assert_eq!(
            hive.read(hive.worker, hive.session, &[&typing]),
            0,
            "a replaced message is not delivered by anything"
        );
        mark("superseded = 0");

        // A resend presses Enter on text that may still stand in the prompt.
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_message_deliveries SET resolution_reason = ?2 WHERE message_id = ?1",
                [
                    typing.as_str(),
                    crate::REDELIVERED_AFTER_AN_UNCONFIRMED_WRITE,
                ],
            )
            .unwrap();
        assert_eq!(hive.read(hive.worker, hive.session, &[&typing]), 0);
        assert_eq!(hive.typed(), [typing]);
    }
}
