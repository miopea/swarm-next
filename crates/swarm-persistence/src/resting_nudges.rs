//! A worker resting while it holds work is told so, once (ADR 0308).
//!
//! An Active task reads as busy, so nothing is handed to its worker and nothing
//! alarms while the worker rests, and merged work waiting for its release
//! reaches Queen only after four hours (ADR 0300). On 2026-12-17 the operator
//! had to tell three resting workers to go on: two with an Active task, idle
//! about 18 and 7 minutes, and one with nineteen tasks waiting for release and
//! an answer from Queen it had held for 8.
//!
//! This reads the workers that hold work and have nothing on its way to them.
//! The API decides from the terminal whether one has rested for five minutes,
//! and then sends it one message from Swarm on the work it holds.
//!
//! ⚠️ ON ITS WAY MEANS IN FLIGHT, NOT QUEUED. A queued message or brief to a
//! worker with an Active task waits behind that task (ADR 0305), and that night
//! two of the three workers had one queued for over an hour. A delivery being
//! typed, or one whose typing is uncertain, is on its way.
//!
//! A CARD IT FILED HOLDS ONLY THE WORK IT IS ABOUT. A pending card on its
//! Active task holds the worker, and one on merged work it releases holds that
//! stay. A card on its other work does not: on 2026-12-17 a worker rested over
//! 15 minutes on an Active task with a granted release unrun, untold, because
//! two questions it had filed hours earlier on other tasks were still open. A
//! card on no task may be about anything, so it still holds the worker.
//!
//! ONCE UNTIL THE WORK MOVES: the task it holds changes state, or Queen, the
//! operator or a card's answer reaches the worker. The worker's own messages do
//! not count, so a worker that answers by telling Queen what it waits on is not
//! told again until she answers. Swarm's own messages do not count either, or
//! the nudge would arm the next one.

use std::collections::BTreeMap;

use rusqlite::{Connection, Transaction, params};
use swarm_domain::{TaskId, WorkerId, WorkerSessionId, release_wait_duration};

use crate::{MessageEnd, TaskStore, TaskStoreError, parse_domain_id};

pub(crate) fn migrate_resting_nudges(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS resting_nudges (
             -- The latest nudge each worker was sent. One is enough: the next
             -- is due only once the work has moved after it.
             worker_id TEXT PRIMARY KEY REFERENCES worker_profiles(id) ON DELETE CASCADE,
             session_id TEXT NOT NULL,
             task_id TEXT NOT NULL,
             message_id TEXT NOT NULL,
             nudged_at INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// The work a resting worker holds, as the nudge names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HeldWork {
    /// Its most recently moved Active task, and how many others are Active.
    Active {
        task_id: TaskId,
        title: String,
        others: usize,
    },
    /// Merged work it releases and nothing recorded holds, while it has
    /// nothing Active: the longest wait, and how many wait in all.
    AwaitingRelease {
        task_id: TaskId,
        title: String,
        waiting_since: i64,
        count: usize,
    },
}

impl HeldWork {
    #[must_use]
    pub const fn task_id(&self) -> TaskId {
        match self {
            Self::Active { task_id, .. } | Self::AwaitingRelease { task_id, .. } => *task_id,
        }
    }
}

/// A running worker that holds work, has nothing on its way to it, and has not
/// been nudged since its work last moved.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RestingHolder {
    pub worker_id: WorkerId,
    pub session_id: WorkerSessionId,
    pub held: HeldWork,
    /// When its work last moved. A nudge answers this moment, and the next is
    /// due only after a later one.
    pub moved_at: i64,
}

/// What became of a nudge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RestingNudge {
    /// Sent on this task.
    Sent { task_id: TaskId },
    /// The worker no longer stands as it was read: its work moved, something
    /// is on its way, or it was nudged meanwhile.
    Stale,
    /// The message queue is full; the next pass tries again.
    QueueFull,
}

impl TaskStore {
    /// The workers holding work with nothing on their way, for the API to
    /// check their terminals.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable or stored data is corrupt.
    pub fn resting_holders(&self, now: i64) -> Result<Vec<RestingHolder>, TaskStoreError> {
        let connection = self.connection()?;
        resting_holders_within(&connection, now)
    }

    /// Sends `worker` its nudge, if it still holds the work moved at
    /// `moved_at` with nothing on its way, and records it.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable or stored data is corrupt.
    pub fn nudge_resting_holder(
        &self,
        worker: WorkerId,
        moved_at: i64,
        rested_seconds: i64,
        now: i64,
    ) -> Result<RestingNudge, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let Some(holder) = resting_holders_within(&transaction, now)?
            .into_iter()
            .find(|holder| holder.worker_id == worker && holder.moved_at == moved_at)
        else {
            return Ok(RestingNudge::Stale);
        };
        let task_id = holder.held.task_id();
        let message = match Self::insert_task_message(
            &transaction,
            task_id,
            MessageEnd::swarm(),
            MessageEnd::worker(worker),
            &nudge_text(&holder.held, rested_seconds, now),
            now,
        ) {
            Ok(message) => message,
            Err(TaskStoreError::TaskMessageQueueFull) => return Ok(RestingNudge::QueueFull),
            Err(error) => return Err(error),
        };
        transaction.execute(
            "INSERT INTO resting_nudges (worker_id, session_id, task_id, message_id, nudged_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(worker_id) DO UPDATE SET
                 session_id = excluded.session_id, task_id = excluded.task_id,
                 message_id = excluded.message_id, nudged_at = excluded.nudged_at",
            params![
                worker.to_string(),
                holder.session_id.to_string(),
                task_id.to_string(),
                message.id,
                now
            ],
        )?;
        transaction.commit()?;
        Ok(RestingNudge::Sent { task_id })
    }
}

/// One held task of one candidate worker.
struct HeldRow {
    worker_id: WorkerId,
    session_id: WorkerSessionId,
    /// When Queen, the operator or a card's answer last reached the worker.
    heard_at: i64,
    nudged_at: i64,
    active: bool,
    task_id: TaskId,
    title: String,
    /// When this task last moved: an Active task's last change, or the start
    /// of an Awaiting release task's wait.
    since: i64,
}

/// Whether worker `$worker` waits on a pending card of its own that is about
/// its Active task or about no task, as SQL. A card on its other work is not
/// what this work waits on (module docs).
macro_rules! waits_on_its_own_card {
    ($worker:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM decision_requests filed
                     WHERE filed.requesting_worker_id = ",
            $worker,
            "
                       AND filed.state = 'pending'
                       AND (NOT EXISTS (SELECT 1 FROM task_decision_membership about
                                        WHERE about.decision_id = filed.id)
                            OR EXISTS (SELECT 1 FROM task_decision_membership about
                                       JOIN tasks held ON held.id = about.task_id
                                       WHERE about.decision_id = filed.id
                                         AND held.assigned_worker_id = ",
            $worker,
            "
                                         AND held.state = 'active'
                                         AND held.removed_at IS NULL)))"
        )
    };
}

/// Whether worker `$worker` filed a pending card on the stay of merged work
/// aliased `$task`, as SQL. One waiting for Queen's grant is not the
/// operator's hold, and its worker waits on it all the same.
macro_rules! its_own_card_holds_the_stay {
    ($worker:literal, $task:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM decision_requests filed
                     WHERE filed.requesting_worker_id = ",
            $worker,
            "
                       AND filed.state = 'pending'
                       AND filed.id IN (SELECT decision_id FROM task_decision_membership
                                        WHERE task_id = ",
            $task,
            ".id))"
        )
    };
}

fn resting_holders_within(
    connection: &Connection,
    now: i64,
) -> Result<Vec<RestingHolder>, TaskStoreError> {
    let mut statement = connection.prepare_cached(concat!(
        "WITH holder AS (
             SELECT worker.id AS worker_id, session.session_id AS session_id,
                    max(COALESCE((SELECT max(heard.delivered_at) FROM task_messages heard
                                  WHERE heard.recipient = 'worker'
                                    AND heard.recipient_worker_id = worker.id
                                    AND heard.sender IN ('queen', 'operator')), 0),
                        COALESCE((SELECT max(answer.delivered_at) FROM decision_deliveries answer
                                  WHERE answer.worker_id = worker.id), 0)) AS heard_at,
                    COALESCE((SELECT nudge.nudged_at FROM resting_nudges nudge
                              WHERE nudge.worker_id = worker.id), 0) AS nudged_at
             FROM worker_profiles worker
             JOIN worker_sessions session
               ON session.worker_id = worker.id AND session.ended_at IS NULL
             WHERE worker.archived_at IS NULL AND worker.role <> 'queen'
               AND NOT EXISTS (SELECT 1 FROM worker_engagements engagement
                               WHERE engagement.worker_id = worker.id
                                 AND engagement.expires_at > ?1)
               AND NOT ",
        crate::permission_prompts::stands_at_a_prompt!("worker.id"),
        "
               AND ",
        crate::worker_sleeps::not_put_to_sleep!("worker.id"),
        "
               AND NOT ",
        waits_on_its_own_card!("worker.id"),
        "
               AND NOT EXISTS (SELECT 1 FROM task_messages sent
                               JOIN task_message_deliveries sending
                                 ON sending.message_id = sent.id
                               WHERE sent.recipient = 'worker'
                                 AND sent.recipient_worker_id = worker.id
                                 AND sending.state IN ('dispatching', 'uncertain'))
               AND NOT EXISTS (SELECT 1 FROM task_dispatches brief
                               WHERE brief.worker_id = worker.id
                                 AND brief.state IN ('dispatching', 'uncertain'))
               AND NOT EXISTS (SELECT 1 FROM decision_deliveries answering
                               WHERE answering.worker_id = worker.id
                                 AND answering.state IN ('dispatching', 'uncertain')))
         SELECT holder.worker_id, holder.session_id, holder.heard_at, holder.nudged_at,
                1, task.id, task.title, task.updated_at
         FROM holder
         JOIN tasks task ON task.assigned_worker_id = holder.worker_id
         WHERE task.state = 'active' AND task.removed_at IS NULL
         UNION ALL
         SELECT holder.worker_id, holder.session_id, holder.heard_at, holder.nudged_at,
                0, task.id, task.title, ",
        crate::release_waits::release_wait_since!("task"),
        "
         FROM holder
         JOIN tasks task ON task.state = 'awaiting_release' AND task.removed_at IS NULL
         WHERE ",
        crate::release_waits::releaser_of!("task"),
        " = holder.worker_id
           AND NOT ",
        its_own_card_holds_the_stay!("holder.worker_id", "task"),
        "
           AND NOT ",
        crate::release_waits::granted_card_holds_release!("task", "?1"),
        "
           AND NOT ",
        crate::release_waits::operator_holds_release!("task"),
        "
           AND NOT ",
        crate::release_cards::release_card_holds_workspace!("task"),
        "
           AND NOT ",
        crate::release_holds::release_is_held!("task"),
        "
           AND NOT ",
        crate::release_waits::queen_holds_release!("task"),
        "
           AND NOT ",
        crate::steps_left::production_carries!("task"),
    ))?;
    let rows = statement
        .query_map([now], |row| {
            Ok(HeldRow {
                worker_id: parse_domain_id(&row.get::<_, String>(0)?)?,
                session_id: parse_domain_id(&row.get::<_, String>(1)?)?,
                heard_at: row.get(2)?,
                nudged_at: row.get(3)?,
                active: row.get(4)?,
                task_id: parse_domain_id(&row.get::<_, String>(5)?)?,
                title: row.get(6)?,
                since: row.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut by_worker: BTreeMap<String, Vec<HeldRow>> = BTreeMap::new();
    for row in rows {
        by_worker
            .entry(row.worker_id.to_string())
            .or_default()
            .push(row);
    }
    Ok(by_worker
        .values()
        .filter_map(|rows| holder_of(rows))
        .collect())
}

/// The holder one worker's rows make, unless it was nudged since they moved.
fn holder_of(rows: &[HeldRow]) -> Option<RestingHolder> {
    let first = rows.first()?;
    let (worker_id, session_id, heard_at, nudged_at) = (
        first.worker_id,
        first.session_id,
        first.heard_at,
        first.nudged_at,
    );
    let moved_at = rows.iter().map(|row| row.since).fold(heard_at, i64::max);
    if nudged_at >= moved_at {
        return None;
    }
    let active = rows.iter().filter(|row| row.active).count();
    let held = if active > 0 {
        let latest = rows
            .iter()
            .filter(|row| row.active)
            .max_by_key(|row| (row.since, row.task_id.to_string()))?;
        HeldWork::Active {
            task_id: latest.task_id,
            title: latest.title.clone(),
            others: active - 1,
        }
    } else {
        let longest = rows
            .iter()
            .min_by_key(|row| (row.since, row.task_id.to_string()))?;
        HeldWork::AwaitingRelease {
            task_id: longest.task_id,
            title: longest.title.clone(),
            waiting_since: longest.since,
            count: rows.len(),
        }
    };
    Some(RestingHolder {
        worker_id,
        session_id,
        held,
        moved_at,
    })
}

const ONCE: &str = "Swarm sends this once until the work moves: a task you hold changes state, or Queen, the operator or a card's answer reaches you.";

fn nudge_text(held: &HeldWork, rested_seconds: i64, now: i64) -> String {
    let rested = release_wait_duration(rested_seconds);
    match held {
        HeldWork::Active {
            task_id,
            title,
            others,
        } => format!(
            "Swarm nudge, not an instruction. Your terminal has rested for {rested} while task {task_id} \"{title}\" is Active{}, and nothing is on its way to you: no message, brief or card answer, and no card of yours waiting. This message authorises nothing. If the work can go on, go on with it. If it cannot, move it to Blocked and name what it waits on, as swarm_transition_task describes, so the wait reaches whoever must move and you can be handed other work. Finished work whose pull request waits for Queen's GO goes to Review. {ONCE}",
            match others {
                0 => String::new(),
                1 => " (and 1 other task of yours is Active)".to_owned(),
                n => format!(" (and {n} other tasks of yours are Active)"),
            },
        ),
        HeldWork::AwaitingRelease {
            task_id,
            title,
            waiting_since,
            count,
        } => format!(
            "Swarm nudge, not an instruction. Your terminal has rested for {rested} with nothing Active, while {} that you release {} in Awaiting release with nothing recorded holding {}, the longest task {task_id} \"{title}\" for {}, and nothing is on its way to you. This message authorises nothing. If Queen's go covers the release, release it the way its repository releases. If it does not, or something holds it, tell Queen on this task with swarm_message_queen what it waits on. {ONCE}",
            match count {
                1 => "1 task".to_owned(),
                n => format!("{n} tasks"),
            },
            if *count == 1 { "waits" } else { "wait" },
            if *count == 1 { "it" } else { "them" },
            release_wait_duration(now - waiting_since),
        ),
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{DecisionRequestKind, DecisionUrgency, ProviderKind, TaskState};

    use super::*;
    use crate::decisions::NewDecisionRequest;
    use crate::release_waits::tests::{
        WORKSPACE, another_worker, hive, park, park_by, release_card_by, run_and_read_back,
    };

    /// Real time, since a task's `updated_at` is the database's clock.
    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    fn active_task(store: &TaskStore, session: WorkerSessionId, title: &str) -> TaskId {
        let task = store.create_task(title, WORKSPACE).unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, session).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        task.id
    }

    fn card_by(store: &TaskStore, worker: WorkerId, task: Option<TaskId>) {
        let actions = vec!["yes".to_owned(), "no".to_owned()];
        store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker,
                task_id: task,
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "May it go?",
                summary: "The step needs a yes.",
                reason: "It changes production.",
                risk: "Hard to undo.",
                evidence: "Staging ran it.",
                suggested_action: "yes",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
    }

    fn nudges_sent(store: &TaskStore, worker: WorkerId) -> Vec<String> {
        store
            .connection()
            .unwrap()
            .prepare(
                "SELECT body FROM task_messages
                 WHERE sender = 'swarm' AND recipient_worker_id = ?1 ORDER BY created_at, id",
            )
            .unwrap()
            .query_map([worker.to_string()], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn a_worker_resting_with_an_active_task_is_nudged_once_until_its_work_moves() {
        let hive = hive();
        let task = active_task(&hive.store, hive.session, "Wire the panel");
        let t = now(&hive.store);

        let holders = hive.store.resting_holders(t).unwrap();
        assert_eq!(holders.len(), 1, "{holders:?}");
        let holder = &holders[0];
        assert_eq!(holder.worker_id, hive.worker);
        assert_eq!(holder.session_id, hive.session);
        assert_eq!(
            holder.held,
            HeldWork::Active {
                task_id: task,
                title: "Wire the panel".to_owned(),
                others: 0
            }
        );
        assert_eq!(
            hive.store
                .nudge_resting_holder(hive.worker, holder.moved_at, 360, t)
                .unwrap(),
            RestingNudge::Sent { task_id: task }
        );
        let sent = nudges_sent(&hive.store, hive.worker);
        assert_eq!(sent.len(), 1);
        assert!(sent[0].contains("is Active"), "{}", sent[0]);
        assert!(sent[0].contains("move it to Blocked"), "{}", sent[0]);

        // Sent once: the same work read again is not a candidate, and a
        // second send for the moment already answered does nothing.
        assert!(hive.store.resting_holders(t + 600).unwrap().is_empty());
        assert_eq!(
            hive.store
                .nudge_resting_holder(hive.worker, holder.moved_at, 960, t + 600)
                .unwrap(),
            RestingNudge::Stale
        );

        // The worker's own message to Queen does not move the work: it may be
        // telling her what it waits on.
        let asked = hive
            .store
            .send_task_message(
                task,
                MessageEnd::worker(hive.worker),
                MessageEnd::queen(),
                "This waits on your GO.",
                t + 700,
            )
            .unwrap();
        assert!(hive.store.resting_holders(t + 800).unwrap().is_empty());
        hive.store
            .mark_task_message_delivered(&asked.id, hive.session, t + 700)
            .unwrap();
        assert!(hive.store.resting_holders(t + 800).unwrap().is_empty());

        // Queen's answer reaching it does: the next rest is nudged again.
        let answer = hive
            .store
            .send_task_message(
                task,
                MessageEnd::queen(),
                MessageEnd::worker(hive.worker),
                "GO.",
                t + 900,
            )
            .unwrap();
        hive.store
            .mark_task_message_delivered(&answer.id, hive.session, t + 900)
            .unwrap();
        let again = hive.store.resting_holders(t + 1300).unwrap();
        assert_eq!(again.len(), 1, "{again:?}");
        assert_eq!(again[0].moved_at, t + 900);
        assert_eq!(
            hive.store
                .nudge_resting_holder(hive.worker, t + 900, 400, t + 1300)
                .unwrap(),
            RestingNudge::Sent { task_id: task }
        );
        assert_eq!(nudges_sent(&hive.store, hive.worker).len(), 2);
    }

    /// What became of the latest nudge's delivery, and why.
    fn nudge_delivery(store: &TaskStore, worker: WorkerId) -> (String, Option<String>) {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT delivery.state, delivery.resolution_reason
                 FROM resting_nudges nudge
                 JOIN task_message_deliveries delivery ON delivery.message_id = nudge.message_id
                 WHERE nudge.worker_id = ?1",
                [worker.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    /// ⚠️ THE FIRST LIVE NUDGE WAS CANCELLED IN THE SECOND IT WAS SENT. The
    /// delivery pass cancelled every queued Swarm message whose task was not
    /// in Awaiting release, written when the release reminder was Swarm's
    /// only message (ADR 0180), so a nudge about an Active task never arrived.
    #[test]
    fn a_nudge_about_active_work_survives_delivery_until_the_work_moves() {
        let hive = hive();
        active_task(&hive.store, hive.session, "Wire the panel");
        let t = now(&hive.store);
        let moved = hive.store.resting_holders(t).unwrap()[0].moved_at;
        hive.store
            .nudge_resting_holder(hive.worker, moved, 360, t)
            .unwrap();
        hive.store.claim_task_messages(t).unwrap();
        let (state, reason) = nudge_delivery(&hive.store, hive.worker);
        assert_ne!(state, "cancelled", "{reason:?}");

        // Its work moved before it arrived: it has nothing to say.
        let other = crate::release_waits::tests::hive();
        let task_two = active_task(&other.store, other.session, "Wire the footer");
        let moved = other.store.resting_holders(t).unwrap()[0].moved_at;
        other
            .store
            .nudge_resting_holder(other.worker, moved, 360, t)
            .unwrap();
        other
            .store
            .transition_task(task_two, TaskState::Blocked)
            .unwrap();
        other.store.claim_task_messages(t).unwrap();
        assert_eq!(
            nudge_delivery(&other.store, other.worker),
            (
                "cancelled".to_owned(),
                Some("the work it nudged about moved before it arrived".to_owned())
            )
        );
    }

    #[test]
    fn a_worker_with_something_in_flight_to_it_is_not_nudged_but_a_queued_one_is() {
        let hive = hive();
        let task = active_task(&hive.store, hive.session, "Wire the panel");
        let t = now(&hive.store);
        let message = hive
            .store
            .send_task_message(
                task,
                MessageEnd::queen(),
                MessageEnd::worker(hive.worker),
                "One more thing.",
                t,
            )
            .unwrap();
        // Queued behind its Active task, it is not on its way (ADR 0305).
        assert_eq!(hive.store.resting_holders(t + 400).unwrap().len(), 1);

        // Being typed, it is.
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_message_deliveries SET state = 'dispatching',
                     claim_id = 'claim', session_id = ?2
                 WHERE message_id = ?1",
                params![message.id, hive.session.to_string()],
            )
            .unwrap();
        assert!(hive.store.resting_holders(t + 400).unwrap().is_empty());
        for state in ["uncertain", "delivered"] {
            hive.store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE task_message_deliveries SET state = ?2 WHERE message_id = ?1",
                    params![message.id, state],
                )
                .unwrap();
            assert_eq!(
                hive.store.resting_holders(t + 400).unwrap().is_empty(),
                state == "uncertain",
                "{state}"
            );
        }
    }

    #[test]
    fn a_card_it_filed_someone_in_its_terminal_and_queen_are_left_alone() {
        let hive = hive();
        let task = active_task(&hive.store, hive.session, "Wire the panel");
        let t = now(&hive.store);
        assert_eq!(hive.store.resting_holders(t).unwrap().len(), 1);

        // Somebody in its terminal.
        assert!(
            hive.store
                .renew_worker_engagement(hive.session, None, t, 60)
                .unwrap()
        );
        assert!(hive.store.resting_holders(t).unwrap().is_empty());
        assert_eq!(hive.store.resting_holders(t + 120).unwrap().len(), 1);

        // A card it filed on its Active task, still pending.
        card_by(&hive.store, hive.worker, Some(task));
        assert!(hive.store.resting_holders(t + 120).unwrap().is_empty());

        // Queen, resting with an Active task of her own, is never one.
        let other = crate::release_waits::tests::hive();
        active_task(&other.store, other.session, "Her own work");
        assert_eq!(other.store.resting_holders(t).unwrap().len(), 1);
        other
            .store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_profiles SET role = 'queen' WHERE id = ?1",
                [other.worker.to_string()],
            )
            .unwrap();
        assert!(other.store.resting_holders(t).unwrap().is_empty());
    }

    #[test]
    fn a_card_it_filed_holds_only_the_work_it_is_about() {
        // A card on its other work leaves it to be told about its Active task.
        let active = hive();
        let task = active_task(&active.store, active.session, "Wire the panel");
        let elsewhere = active
            .store
            .create_task("Ask about the colours", WORKSPACE)
            .unwrap()
            .id;
        card_by(&active.store, active.worker, Some(elsewhere));
        let t = now(&active.store);
        let holders = active.store.resting_holders(t).unwrap();
        assert_eq!(holders.len(), 1, "a card on other work does not hold it");
        assert_eq!(holders[0].held.task_id(), task);

        // A card on no task may be about this one, so it holds the worker.
        card_by(&active.store, active.worker, None);
        assert!(active.store.resting_holders(t).unwrap().is_empty());

        // Merged work it releases: its own card on one stay, a command card
        // waiting for Queen's grant, holds that stay and not the other.
        let release = hive();
        release.store.set_queen_grants(true, t).unwrap();
        let first = park(&release, "Ship the header", t - 3 * 3600);
        park(&release, "Ship the footer", t - 600);
        release
            .store
            .create_command_request(
                &NewDecisionRequest {
                    requesting_worker_id: release.worker,
                    task_id: Some(first),
                    kind: DecisionRequestKind::Approval,
                    urgency: DecisionUrgency::Normal,
                    title: "Run the release once",
                    summary: "One release of the merged work.",
                    reason: "Queen said to release it.",
                    risk: "",
                    evidence: "",
                    suggested_action: "",
                    allowed_actions: &[],
                    operator_actions: &[],
                    questions: &[],
                    deadline: None,
                    requested_command: Some("scripts/release.sh --sha 0123456789abcdef"),
                    requested_script: None,
                },
                &[],
            )
            .unwrap();
        let holders = release.store.resting_holders(t).unwrap();
        assert_eq!(holders.len(), 1, "{holders:?}");
        assert!(
            matches!(
                holders[0].held,
                HeldWork::AwaitingRelease { task_id, count: 1, .. } if task_id != first
            ),
            "{holders:?}"
        );
    }

    #[test]
    fn merged_work_it_releases_is_held_work_only_while_nothing_holds_it_and_nothing_is_active() {
        let hive = hive();
        let t = now(&hive.store);
        let first = park(&hive, "Ship the header", t - 3 * 3600);
        let second = park(&hive, "Ship the footer", t - 600);

        let holders = hive.store.resting_holders(t).unwrap();
        assert_eq!(holders.len(), 1, "{holders:?}");
        assert_eq!(
            holders[0].held,
            HeldWork::AwaitingRelease {
                task_id: first,
                title: "Ship the header".to_owned(),
                waiting_since: t - 3 * 3600,
                count: 2,
            }
        );
        assert_eq!(holders[0].moved_at, t - 600);

        // A card on the stay waits on the operator, and holds it, even when
        // somebody else filed it.
        let (other, _) = another_worker(&hive, "Fern", "/workspace/fern");
        card_by(&hive.store, other, Some(second));
        let holders = hive.store.resting_holders(t).unwrap();
        assert_eq!(holders.len(), 1);
        assert!(
            matches!(holders[0].held, HeldWork::AwaitingRelease { count: 1, .. }),
            "{holders:?}"
        );
        assert_eq!(
            hive.store
                .nudge_resting_holder(hive.worker, holders[0].moved_at, 300, t - 300)
                .unwrap(),
            RestingNudge::Sent { task_id: first }
        );
        let sent = nudges_sent(&hive.store, hive.worker);
        assert!(
            sent[0].contains("1 task that you release waits in Awaiting release"),
            "{}",
            sent[0]
        );
        assert!(sent[0].contains("for 2 h 55 min,"), "{}", sent[0]);
        assert!(sent[0].contains("rested for 5 min"), "{}", sent[0]);

        // An Active task is what it holds once it has one.
        let task = active_task(&hive.store, hive.session, "Wire the panel");
        let holders = hive.store.resting_holders(t + 60).unwrap();
        assert_eq!(holders.len(), 1);
        assert_eq!(holders[0].held.task_id(), task);
    }

    /// ADR 0331: a spare worker's granted release card that can still run
    /// holds the merged work the main worker releases for it (ADR 0252), the
    /// card's task and its sibling alike. A refused card holds nothing, and
    /// once the card has run and been read back the main worker is nudged.
    #[test]
    fn a_spares_granted_release_card_holds_the_main_workers_release_nudge() {
        let hive = hive();
        let (spare, spare_session) = another_worker(&hive, "Petal 2", WORKSPACE);
        for worker in [hive.worker, spare] {
            hive.store
                .set_worker_repository(worker, Some("petal"))
                .unwrap();
        }
        let t = now(&hive.store);
        let carded = park_by(&hive, spare_session, "Ship the callback", t - 3_600);
        park_by(&hive, spare_session, "Ship the writes", t - 600);
        let main_holds_both = |at: i64| {
            let holders = hive.store.resting_holders(at).unwrap();
            holders.len() == 1
                && holders[0].worker_id == hive.worker
                && matches!(holders[0].held, HeldWork::AwaitingRelease { count: 2, .. })
        };
        assert!(main_holds_both(t));

        release_card_by(&hive, spare, carded, None);
        assert!(main_holds_both(t), "a refused card holds nothing");

        let card = release_card_by(&hive, spare, carded, Some(t - 60));
        let holders = hive.store.resting_holders(t).unwrap();
        assert!(holders.is_empty(), "{holders:?}");

        run_and_read_back(&hive, spare, card);
        assert!(main_holds_both(t + 60));
    }

    #[test]
    fn a_worker_holding_nothing_or_not_running_is_not_read() {
        let hive = hive();
        let t = now(&hive.store);
        // Ready work is handed out by dispatch, not nudged.
        let task = hive.store.create_task("Unstarted", WORKSPACE).unwrap();
        hive.store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        hive.store.assign_task(task.id, hive.session).unwrap();
        assert!(hive.store.resting_holders(t).unwrap().is_empty());

        // Active work of a worker with no running session.
        let idle = hive
            .store
            .create_worker("Moss", ProviderKind::ClaudeCode, WORKSPACE, false, 3)
            .unwrap();
        let session = WorkerSessionId::new();
        hive.store.bind_worker_session(idle.id, session).unwrap();
        active_task(&hive.store, session, "Wire the panel");
        assert_eq!(hive.store.resting_holders(t).unwrap().len(), 1);
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = ?2 WHERE session_id = ?1",
                params![session.to_string(), t],
            )
            .unwrap();
        assert!(hive.store.resting_holders(t).unwrap().is_empty());
    }
}
