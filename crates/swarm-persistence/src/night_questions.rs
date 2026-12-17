//! A worker's question in its terminal while night watch is on (ADR 0310).
//!
//! Nobody answers a question in a terminal at night, and a worker standing at
//! one does nothing else: it takes no task, and it is not resting, so it is
//! not nudged. On 2026-12-17 one stood at its question for seven hours with
//! its task Active, while the same question sat on a card of its own.
//!
//! So while the operator is on night watch, the worker's grant mod asks Swarm
//! before the question opens, and Swarm refuses it. Night watch is the
//! operator's presence: turned on by hand, or scheduled and not yet ended by
//! their return to Swarm on desktop. This reads what the refusal can say: when
//! the night ends, the worker's Active task, and its own pending card on that
//! task. A question is still never answered for the operator (ADR 0275): it
//! goes to a card, where they answer it.

use rusqlite::{OptionalExtension as _, params};
use swarm_domain::{DecisionRequestId, PresenceMode, TaskId, WorkerId};

use crate::{TaskStore, TaskStoreError, parse_domain_id};

/// What a worker's question meets at night. Outside night watch there is none,
/// and the question waits for a person as it always has.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NightQuestion {
    /// When the scheduled night ends, as a person reads it: `07:00
    /// America/New_York`. None for night watch turned on by hand with no
    /// schedule, which ends when the operator returns.
    pub ends: Option<String>,
    /// The worker's Active task, if it has one.
    pub task: Option<TaskId>,
    /// Its own newest pending card on that task, and the card's title.
    pub card: Option<(DecisionRequestId, String)>,
}

impl TaskStore {
    /// What refuses `worker`'s question at `now`, or `None` when the operator
    /// is not on night watch then.
    ///
    /// # Errors
    /// Returns persistence, presence or night watch configuration errors.
    pub fn night_question(
        &self,
        worker: WorkerId,
        now: i64,
    ) -> Result<Option<NightQuestion>, TaskStoreError> {
        let connection = self.connection()?;
        if crate::presence::operator_presence_from_connection(&connection, now)?.mode
            != PresenceMode::NightWatch
        {
            return Ok(None);
        }
        let ends = match crate::night_watch::read(&connection)? {
            Some(night) if night.in_hours(now)? => Some(night.end_label()),
            _ => None,
        };
        let task = connection
            .query_row(
                "SELECT id FROM tasks
                 WHERE assigned_worker_id = ?1 AND state = 'active' AND removed_at IS NULL
                 ORDER BY updated_at DESC, id DESC LIMIT 1",
                [worker.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|id| parse_domain_id::<TaskId>(&id))
            .transpose()?;
        let card = match task {
            None => None,
            Some(task) => connection
                .query_row(
                    "SELECT card.id, card.title FROM decision_requests card
                     WHERE card.requesting_worker_id = ?1 AND card.state = 'pending'
                       AND card.id IN (SELECT decision_id FROM task_decision_membership
                                       WHERE task_id = ?2)
                     ORDER BY card.created_at DESC, card.id DESC LIMIT 1",
                    params![worker.to_string(), task.to_string()],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?
                .map(|(id, title)| Ok::<_, TaskStoreError>((parse_domain_id(&id)?, title)))
                .transpose()?,
        };
        Ok(Some(NightQuestion { ends, task, card }))
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{DecisionRequestKind, DecisionUrgency, TaskState};

    use super::*;
    use crate::NightWatchConfiguration;
    use crate::decisions::NewDecisionRequest;
    use crate::release_waits::tests::{WORKSPACE, hive};

    /// Night watch on from 22:00 to 07:00 UTC, or off.
    fn night_watch(store: &TaskStore, enabled: bool) {
        store
            .set_night_watch_configuration(
                &NightWatchConfiguration::new(enabled, "UTC", 22 * 60, 7 * 60).unwrap(),
            )
            .unwrap();
    }

    /// 2026-12-17 at `hour`:00 UTC.
    fn at(hour: i64) -> i64 {
        1_797_465_600 + hour * 3600
    }

    fn card_on(
        store: &TaskStore,
        worker: WorkerId,
        task: TaskId,
        title: &str,
    ) -> DecisionRequestId {
        let actions = vec!["The operator".to_owned(), "A test account".to_owned()];
        store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker,
                task_id: Some(task),
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title,
                summary: "Who claims the test item?",
                reason: "The test needs one person to claim it.",
                risk: "",
                evidence: "",
                suggested_action: "The operator",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap()
            .id
    }

    #[test]
    fn at_night_a_question_meets_its_own_card_on_its_active_task() {
        let hive = hive();
        // No night watch set, or set off: every question waits for a person.
        assert_eq!(hive.store.night_question(hive.worker, at(4)).unwrap(), None);
        night_watch(&hive.store, false);
        assert_eq!(hive.store.night_question(hive.worker, at(4)).unwrap(), None);

        night_watch(&hive.store, true);
        assert_eq!(
            hive.store.night_question(hive.worker, at(12)).unwrap(),
            None,
            "day"
        );
        let ends = Some("07:00 UTC".to_owned());
        assert_eq!(
            hive.store.night_question(hive.worker, at(4)).unwrap(),
            Some(NightQuestion {
                ends: ends.clone(),
                task: None,
                card: None
            }),
            "a worker with no Active task"
        );

        // Night watch is the operator's presence. Turned on by hand by day it
        // holds, with no end to name; their return to Swarm on desktop ends
        // the night's watch.
        hive.store
            .set_manual_presence(Some(PresenceMode::NightWatch), at(12))
            .unwrap();
        assert_eq!(
            hive.store
                .night_question(hive.worker, at(12))
                .unwrap()
                .map(|night| night.ends),
            Some(None)
        );
        hive.store.set_manual_presence(None, at(12)).unwrap();
        hive.store
            .record_presence_observation_with_return(
                swarm_domain::PresenceDeviceId::new(),
                swarm_domain::PresenceDeviceClass::Desktop,
                swarm_domain::PresenceObservationState::Active,
                true,
                at(4),
            )
            .unwrap();
        assert_eq!(
            hive.store.night_question(hive.worker, at(5)).unwrap(),
            None,
            "the operator came back"
        );
        assert!(
            hive.store
                .night_question(hive.worker, at(28))
                .unwrap()
                .is_some(),
            "the next night"
        );

        let task = hive
            .store
            .create_task("Prove the flow", WORKSPACE)
            .unwrap()
            .id;
        hive.store.transition_task(task, TaskState::Ready).unwrap();
        hive.store.assign_task(task, hive.session).unwrap();
        hive.store.transition_task(task, TaskState::Active).unwrap();
        let elsewhere = hive.store.create_task("Another", WORKSPACE).unwrap().id;
        card_on(&hive.store, hive.worker, elsewhere, "About other work");
        assert_eq!(
            hive.store.night_question(hive.worker, at(28)).unwrap(),
            Some(NightQuestion {
                ends: ends.clone(),
                task: Some(task),
                card: None
            }),
            "a card on other work is not this question's card"
        );

        card_on(&hive.store, hive.worker, task, "Older question");
        let newest = card_on(&hive.store, hive.worker, task, "Who claims the test item?");
        assert_eq!(
            hive.store.night_question(hive.worker, at(28)).unwrap(),
            Some(NightQuestion {
                ends,
                task: Some(task),
                card: Some((newest, "Who claims the test item?".to_owned()))
            })
        );
    }
}
