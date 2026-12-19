//! A message its reader has already read on the task is not typed to it again
//! (ADR 0271).
//!
//! A message waits until its recipient's terminal rests. A busy recipient reads
//! it sooner, in the task's history, and acts on it. Nothing recorded that, so
//! the same message was typed to it afterwards. In the week to 2026-12-12, 546
//! of the 4,017 messages typed to Queen were ones she had already read, and 111
//! of the 748 one-time approvals workers used were typed after the command had
//! run. An answered card is the same: its worker reads the answer while it
//! works, acts on it, and was then typed it as if it were new (ADR 0323).

use rusqlite::{OptionalExtension, params};
use swarm_domain::{ControlRoomEventKind, DecisionRequestId, WorkerId, WorkerSessionId};

use crate::decisions::{DECISION_DISPATCH, decision_dispatch_from_row};
use crate::{
    DecisionDispatch, REDELIVERED_AFTER_AN_UNCONFIRMED_WRITE, TaskStore, TaskStoreError,
    insert_control_room_event,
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

    /// Records an answered card that still waited as delivered to the worker
    /// that filed it and has just read it in full, and returns what the typed
    /// line would have told it (ADR 0323). `None` when this read delivered
    /// nothing.
    ///
    /// Only the requester's own read counts, in its running session, and only
    /// while the answer is queued: one being typed at this moment, or whose
    /// arrival is not confirmed, keeps its own outcome.
    ///
    /// # Errors
    /// Propagates persistence failures. Nothing is recorded then, and the
    /// answer is typed as before.
    pub fn deliver_answer_read(
        &self,
        reader: WorkerId,
        session: WorkerSessionId,
        decision: DecisionRequestId,
        now: i64,
    ) -> Result<Option<DecisionDispatch>, TaskStoreError> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let answer = tx
            .query_row(
                &format!(
                    "{DECISION_DISPATCH}
                     WHERE dd.state = 'queued' AND dd.decision_id = ?1
                       AND dd.worker_id = ?2 AND ws.session_id = ?3"
                ),
                params![
                    decision.to_string(),
                    reader.to_string(),
                    session.to_string()
                ],
                decision_dispatch_from_row,
            )
            .optional()?;
        if answer.is_some() {
            tx.execute(
                "UPDATE decision_deliveries
                 SET state = 'delivered', session_id = ?2, delivered_at = ?3, updated_at = ?3
                 WHERE decision_id = ?1 AND state = 'queued'",
                params![decision.to_string(), session.to_string(), now],
            )?;
            insert_control_room_event(&tx, ControlRoomEventKind::DecisionsChanged)?;
        }
        tx.commit()?;
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        DecisionRequestId, DecisionRequestKind, DecisionUrgency, ProviderKind, TaskId, TaskState,
        WorkerId, WorkerMessagePurpose, WorkerSessionId,
    };

    use crate::{
        CommandGrantOutcome, GRANT_COMMAND_ACTION, NewDecisionRequest, TaskMessageResult, TaskStore,
    };

    const SWAP: &str = "./swap --slot sale";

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

        /// A command card the worker filed, answered with `action`.
        fn answered_card(&self, action: &str) -> DecisionRequestId {
            let card = self
                .store
                .create_decision_request(&NewDecisionRequest {
                    requesting_worker_id: self.worker,
                    task_id: Some(self.task),
                    kind: DecisionRequestKind::Approval,
                    urgency: DecisionUrgency::Normal,
                    title: "Swap the sale page live?",
                    summary: "One swap, then a check.",
                    reason: "The permission check denied it.",
                    risk: "",
                    evidence: "",
                    suggested_action: "",
                    allowed_actions: &[],
                    operator_actions: &[],
                    questions: &[],
                    deadline: None,
                    requested_command: Some(SWAP),
                    requested_script: None,
                })
                .unwrap()
                .id;
            self.store
                .resolve_decision_request(card, action, "Then check the prices.", "inbox")
                .unwrap();
            card
        }

        fn run_the_swap(&self) {
            let grant = self
                .store
                .live_command_grant(self.worker, SWAP)
                .unwrap()
                .expect("the grant is live");
            assert!(self.store.spend_command_grant(&grant.source).unwrap());
        }

        fn typed_answers(&self) -> Vec<(DecisionRequestId, CommandGrantOutcome)> {
            self.store
                .claim_decision_deliveries(300)
                .unwrap()
                .into_iter()
                .map(|answer| (answer.decision_id, answer.command))
                .collect()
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

    /// ADR 0323: a worker read its grant while it worked, ran the command, and
    /// was then typed the grant as if it were new.
    #[test]
    fn an_answer_its_worker_read_is_not_typed_and_one_it_did_not_read_is() {
        let hive = hive();
        let read = hive.answered_card(GRANT_COMMAND_ACTION);
        let unread = hive.answered_card(crate::decisions::OPERATOR_DISMISS_ACTION);

        let told = hive
            .store
            .deliver_answer_read(hive.worker, hive.session, read, 200)
            .unwrap()
            .expect("its first read delivers it");
        assert_eq!(told.note, "Then check the prices.");
        assert_eq!(
            told.command,
            CommandGrantOutcome::Granted {
                command: SWAP.into()
            }
        );
        assert!(
            hive.store
                .deliver_answer_read(hive.worker, hive.session, read, 210)
                .unwrap()
                .is_none(),
            "a second read records nothing new"
        );
        assert_eq!(
            hive.typed_answers(),
            [(
                unread,
                CommandGrantOutcome::NotGranted {
                    command: SWAP.into()
                }
            )]
        );
        hive.run_the_swap();
    }

    #[test]
    fn an_answer_typed_after_its_command_started_says_the_grant_is_used() {
        let hive = hive();
        let card = hive.answered_card(GRANT_COMMAND_ACTION);
        hive.run_the_swap();

        let typed = hive.typed_answers();
        assert_eq!(typed.len(), 1);
        assert_eq!(typed[0].0, card);
        assert!(
            matches!(&typed[0].1, CommandGrantOutcome::Used { command, at }
                if command == SWAP && *at > 0),
            "{typed:?}"
        );
        assert!(
            hive.store
                .deliver_answer_read(hive.worker, hive.session, card, 310)
                .unwrap()
                .is_none(),
            "an answer being typed keeps its own outcome"
        );
        assert!(hive.store.complete_decision_delivery(card, 320).unwrap());
    }

    #[test]
    fn only_the_worker_that_asked_in_its_running_session_delivers_an_answer() {
        let hive = hive();
        let (other, other_session) = worker(&hive.store, "Depot");
        let card = hive.answered_card(GRANT_COMMAND_ACTION);
        for (reader, session, why) in [
            (other, other_session, "another worker"),
            (hive.queen, hive.queen_session, "Queen"),
            (
                hive.worker,
                WorkerSessionId::new(),
                "a session that is not open",
            ),
            (hive.worker, other_session, "another worker's session"),
        ] {
            assert!(
                hive.store
                    .deliver_answer_read(reader, session, card, 200)
                    .unwrap()
                    .is_none(),
                "{why}"
            );
        }
        assert_eq!(hive.typed_answers().len(), 1);
    }
}
