//! Queen's own limits (ADR 0249).
//!
//! A command card she may grant and has left past its limit is handed to the
//! operator, as a card she hands on herself is. A draft or review of hers
//! left untouched past its limit is listed in the operator's Needs you. Both
//! limits follow the operator's Night Watch hours.

use rusqlite::{Connection, params};
use swarm_domain::{
    ControlRoomEventKind, DecisionRequestId, DecisionUrgency, QueenClock, QueenWork, TaskId,
    queen_due,
};

use crate::night_watch::NightWatchConfiguration;
use crate::queen_grants::queen_card;
use crate::task_waits::{
    pending_decision_holds, review_owed_by_worker, unfinished_prerequisite_holds,
};
use crate::{TaskStore, TaskStoreError, insert_control_room_event};

/// How a card Swarm handed on for Queen says why. Her grant tool reads it to
/// tell her the card went for her limit, not by her hand.
pub(crate) const LIMIT_HANDOFF_PREFIX: &str = "Queen's limit passed";

/// At most this many of Queen's cards, drafts or reviews are read in one
/// pass. Her list is far shorter; the bound keeps a flood from becoming one
/// unbounded read.
const MAX_READ: i64 = 256;

impl QueenClock for NightWatchConfiguration {
    fn is_night(&self, at: i64) -> Option<bool> {
        self.in_hours(at).ok()
    }

    fn next_night_end(&self, at: i64) -> Option<i64> {
        self.next_end(at).ok()
    }
}

/// A draft or review of Queen's, untouched past her limit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LateQueenWork {
    pub(crate) task_id: TaskId,
    pub(crate) title: String,
    pub(crate) state: String,
    pub(crate) worker_name: Option<String>,
    pub(crate) untouched_since: i64,
    pub(crate) due_at: i64,
}

/// Queen's drafts and reviews: the drafts and reviews on her list
/// (`ACTIONABLE_TASKS`), less any a pending decision holds, since its card is
/// the wait. `since` is when it was last hers afresh.
///
/// For a draft: its last change, a prerequisite's finish, a decision's
/// answer, or her own last activity or message on it.
///
/// For a review, ONLY A MOVE RESTARTS HER CLOCK (ADR 0304): its entry into
/// Review, a worker's answer to a hand-back or to a message of hers that
/// needed one (ADR 0269), a prerequisite's finish or a decision's answer.
/// Nothing of hers short of moving it counts. A message or a receipt let a
/// review sit for days while each touch read as progress.
const QUEEN_DRAFTS_AND_REVIEWS: &str = concat!(
    "SELECT task.id, task.title, task.state, worker.name,
         MAX(CASE WHEN task.state = 'review'
                  THEN COALESCE((SELECT entry.occurred_at FROM task_activity entry
                                 WHERE entry.task_id = task.id AND entry.kind = 'state_changed'
                                   AND entry.to_state = 'review'
                                 ORDER BY entry.sequence DESC LIMIT 1), task.updated_at)
                  ELSE task.updated_at END,
             COALESCE((SELECT MAX(returned.answered_at) FROM task_returned_reviews returned
                       WHERE returned.task_id = task.id), 0),
             COALESCE((SELECT MIN(report.created_at) FROM task_messages report
                       WHERE report.task_id = task.id AND report.sender = 'worker'
                         AND report.sender_worker_id = task.assigned_worker_id
                         AND report.id > (SELECT MAX(ask.id) FROM task_messages ask
                             WHERE ask.task_id = task.id AND ask.needs_answer = 1)), 0),
             COALESCE((SELECT MAX(upstream.updated_at) FROM task_prerequisites gate
                       JOIN tasks upstream ON upstream.id = gate.prerequisite_id
                       WHERE gate.task_id = task.id), 0),
             COALESCE((SELECT MAX(decision.resolved_at) FROM task_decision_membership membership
                       JOIN decision_requests decision ON decision.id = membership.decision_id
                       WHERE membership.task_id = task.id), 0),
             CASE WHEN task.state = 'review' THEN 0 ELSE
             COALESCE((SELECT MAX(activity.occurred_at) FROM task_activity activity
                       JOIN worker_profiles queen ON queen.id = activity.actor_id AND queen.role = 'queen'
                       WHERE activity.task_id = task.id), 0) END,
             CASE WHEN task.state = 'review' THEN 0 ELSE
             COALESCE((SELECT MAX(message.created_at) FROM task_messages message
                       WHERE message.task_id = task.id AND message.sender = 'queen'), 0) END
         ) AS since
     FROM tasks task
     LEFT JOIN worker_profiles worker ON worker.id = task.assigned_worker_id
     WHERE task.removed_at IS NULL AND task.state IN ('draft','review')
       AND NOT ",
    unfinished_prerequisite_holds!("task"),
    "
       AND NOT (task.state = 'review' AND ",
    review_owed_by_worker!("task"),
    ")
       AND NOT ",
    pending_decision_holds!("task"),
    "
     ORDER BY since, task.id LIMIT ?1"
);

/// Queen's drafts and reviews whose limit has passed at `now`, longest
/// untouched first.
pub(crate) fn late_queen_work(
    connection: &Connection,
    now: i64,
) -> Result<Vec<LateQueenWork>, TaskStoreError> {
    let clock = crate::night_watch::read(connection)?;
    let clock = clock.as_ref().map(|clock| clock as &dyn QueenClock);
    let mut statement = connection.prepare(QUEEN_DRAFTS_AND_REVIEWS)?;
    let rows = statement.query_map([MAX_READ], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, i64>(4)?,
        ))
    })?;
    let mut late = Vec::new();
    for row in rows {
        let (id, title, state, worker_name, since) = row?;
        let due_at = queen_due(QueenWork::DraftOrReview, since, clock);
        if due_at > now {
            continue;
        }
        late.push(LateQueenWork {
            task_id: id
                .parse()
                .map_err(|_| TaskStoreError::IntegrityFailure("task id".into()))?,
            title,
            state,
            worker_name,
            untouched_since: since,
            due_at,
        });
    }
    Ok(late)
}

/// How long before her limit Queen is reminded of a review (ADR 0304): half
/// of it by day, and 07:00 at night, an hour before the 08:00 limit.
const REMINDED_BEFORE_LIMIT_SECONDS: i64 = 3_600;

/// A review of Queen's past half her limit, as her review names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueenReviewNearLimit {
    pub task_id: TaskId,
    pub title: String,
    /// When it last became hers afresh: only a move restarts it.
    pub hers_since: i64,
    /// When it goes to the operator's Needs you.
    pub due_at: i64,
}

impl TaskStore {
    /// Queen's reviews within an hour of her limit or past it, at `now`,
    /// longest hers first (ADR 0304). Her review names each one, so she is
    /// reminded before the operator is asked.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn queen_reviews_near_limit(
        &self,
        now: i64,
    ) -> Result<Vec<QueenReviewNearLimit>, TaskStoreError> {
        let connection = self.connection()?;
        let clock = crate::night_watch::read(&connection)?;
        let clock = clock.as_ref().map(|clock| clock as &dyn QueenClock);
        let mut statement = connection.prepare(QUEEN_DRAFTS_AND_REVIEWS)?;
        let rows = statement.query_map([MAX_READ], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(4)?,
            ))
        })?;
        let mut near = Vec::new();
        for row in rows {
            let (id, title, state, since) = row?;
            if state != "review" {
                continue;
            }
            let due_at = queen_due(QueenWork::DraftOrReview, since, clock);
            if due_at.saturating_sub(REMINDED_BEFORE_LIMIT_SECONDS) > now {
                continue;
            }
            near.push(QueenReviewNearLimit {
                task_id: id
                    .parse()
                    .map_err(|_| TaskStoreError::IntegrityFailure("task id".into()))?,
                title,
                hers_since: since,
                due_at,
            });
        }
        Ok(near)
    }
}

/// The words Needs you shows for one late draft or review.
pub(crate) fn late_work_needs(
    connection: &Connection,
    work: &LateQueenWork,
) -> Result<String, TaskStoreError> {
    let clock = crate::night_watch::read(connection)?;
    let due = clock.as_ref().map_or_else(
        || utc_label(work.due_at),
        |clock| clock.local_label(work.due_at),
    );
    Ok(format!(
        "Queen has left this {} untouched past her limit, {due} (ADR 0249). \
         Ask her at her prompt, or move it yourself.",
        work.state
    ))
}

fn utc_label(at: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(at, 0).map_or_else(
        || at.to_string(),
        |at| at.format("%Y-%m-%d %H:%MZ").to_string(),
    )
}

/// One of Queen's pending command cards and when her limit on it passes.
struct QueenCard {
    id: DecisionRequestId,
    urgency: DecisionUrgency,
    due_at: i64,
    at_night: bool,
}

fn queen_cards(connection: &Connection) -> Result<Vec<QueenCard>, TaskStoreError> {
    let clock = crate::night_watch::read(connection)?;
    let clock = clock.as_ref().map(|clock| clock as &dyn QueenClock);
    let mut statement = connection.prepare(concat!(
        "SELECT d.id, d.created_at, d.urgency FROM decision_requests d
         WHERE d.state = 'pending' AND d.hive_id = (
             SELECT hive_id FROM local_hive_identity WHERE singleton = 1
         ) AND ",
        queen_card!("d"),
        " ORDER BY d.created_at, d.id LIMIT ?1"
    ))?;
    let rows = statement.query_map([MAX_READ], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let unreadable = || TaskStoreError::IntegrityFailure("Queen's command card".to_owned());
    let mut cards = Vec::new();
    for row in rows {
        let (id, filed_at, urgency) = row?;
        cards.push(QueenCard {
            id: id.parse().map_err(|_| unreadable())?,
            urgency: urgency.parse().map_err(|_| unreadable())?,
            due_at: queen_due(QueenWork::Card, filed_at, clock),
            at_night: clock.and_then(|clock| clock.is_night(filed_at)) == Some(true),
        });
    }
    Ok(cards)
}

impl TaskStore {
    /// Hands every command card Queen has left past her limit to the
    /// operator (ADR 0249): 30 minutes from its filing by day, 2 hours when
    /// it was filed at night.
    ///
    /// It goes as a card she hands on goes (ADR 0243): it joins the
    /// operator's Needs you, notifies them, and is no longer hers to grant.
    /// Its reason says her limit passed. Running it again hands on nothing
    /// new.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn hand_late_queen_cards_on(&self, now: i64) -> Result<usize, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let mut handed = 0;
        for card in queen_cards(&transaction)?
            .into_iter()
            .filter(|card| card.due_at <= now)
        {
            let limit = if card.at_night {
                "2 hours for a card filed at night"
            } else {
                "30 minutes for a card filed by day"
            };
            let reason = format!(
                "{LIMIT_HANDOFF_PREFIX}: {limit}, and she had not answered it. \
                 Swarm handed it to you (ADR 0249)."
            );
            let changed = transaction.execute(
                "UPDATE decision_requests SET queen_handoff_at = ?2, queen_handoff_reason = ?3,
                     updated_at = unixepoch()
                 WHERE id = ?1 AND state = 'pending' AND queen_handoff_at IS NULL",
                params![card.id.to_string(), now, reason],
            )?;
            if changed == 1 {
                crate::notifications::enqueue_decision_notifications(
                    &transaction,
                    card.id,
                    card.urgency,
                    now,
                )?;
                handed += 1;
            }
        }
        if handed > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
        }
        transaction.commit()?;
        Ok(handed)
    }

    /// When Queen's limit next passes on a card still hers, so the
    /// coordinator wakes then rather than at its next tick.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn next_queen_card_limit(&self, now: i64) -> Result<Option<i64>, TaskStoreError> {
        let connection = self.connection()?;
        Ok(queen_cards(&connection)?
            .into_iter()
            .map(|card| card.due_at)
            .filter(|due| *due > now)
            .min())
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        DecisionRequestId, DecisionRequestKind, DecisionUrgency, NextMoveOwner, ProviderKind,
        TaskActivityActor, TaskId, TaskState, WorkerId, WorkerSessionId,
    };

    use crate::night_watch::NightWatchConfiguration;
    use crate::{MessageEnd, NewDecisionRequest, QueenReviewNearLimit, TaskStore, TaskStoreError};

    const HOUR: i64 = 3600;
    const RELEASE: &str = "scripts/release.sh --sha 0123456789abcdef";

    struct Hive {
        store: TaskStore,
        queen: WorkerId,
        worker: WorkerId,
        session: WorkerSessionId,
    }

    fn hive() -> Hive {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap().id;
        store
            .bind_worker_session(queen, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker(
                "Shop",
                ProviderKind::ClaudeCode,
                "/workspace/shop",
                false,
                1,
            )
            .unwrap()
            .id;
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker, session).unwrap();
        Hive {
            store,
            queen,
            worker,
            session,
        }
    }

    fn card(worker: WorkerId, task: TaskId) -> NewDecisionRequest<'static> {
        NewDecisionRequest {
            requesting_worker_id: worker,
            task_id: Some(task),
            kind: DecisionRequestKind::Approval,
            urgency: DecisionUrgency::Normal,
            title: "Run the reviewed release once",
            summary: "One release of the reviewed work.",
            reason: "Queen reviewed the work and said to release it.",
            risk: "",
            evidence: "",
            suggested_action: "",
            allowed_actions: &[],
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: Some(RELEASE),
            requested_script: None,
        }
    }

    /// A task of the worker's, moved to Review.
    fn review(hive: &Hive, title: &str) -> TaskId {
        let task = hive.store.create_task(title, "/workspace/shop").unwrap().id;
        hive.store.transition_task(task, TaskState::Ready).unwrap();
        hive.store.assign_task(task, hive.session).unwrap();
        hive.store.transition_task(task, TaskState::Active).unwrap();
        hive.store.transition_task(task, TaskState::Review).unwrap();
        task
    }

    fn changed_at(store: &TaskStore, task: TaskId) -> i64 {
        store.get_task(task).unwrap().updated_at
    }

    /// When the task last entered Review, as its history records it.
    fn entered_review(store: &TaskStore, task: TaskId) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT occurred_at FROM task_activity
                 WHERE task_id = ?1 AND kind = 'state_changed' AND to_state = 'review'
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// Queen's late drafts and reviews at `now`, as Needs you lists them.
    fn late(store: &TaskStore, now: i64) -> Vec<(TaskId, String, i64)> {
        store
            .operator_waits(now)
            .unwrap()
            .into_iter()
            .filter_map(|wait| {
                wait.queen_late
                    .map(|late| (wait.task_id, late.state, late.due_at))
            })
            .collect()
    }

    /// What the badge and the push notifications read at `now`.
    fn needs_you(store: &TaskStore, now: i64) -> Vec<String> {
        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        crate::attention::needs_you_subjects(&transaction, now)
            .unwrap()
            .into_iter()
            .map(|subject| subject.subject_key)
            .collect()
    }

    fn card_in_needs_you(store: &TaskStore, id: DecisionRequestId, now: i64) -> bool {
        needs_you(store, now).contains(&format!("decision:{id}"))
    }

    /// The operator's night, in UTC, from an hour before `at` until `hours`
    /// after the minute `at` falls in. Night Watch itself stays off: the
    /// hours are what the limits read.
    fn night_around(store: &TaskStore, at: i64, hours: i64) -> i64 {
        let minute = at.rem_euclid(24 * HOUR) / 60;
        let start = u16::try_from((minute + 1440 - 60) % 1440).unwrap();
        let end = u16::try_from((minute + hours * 60) % 1440).unwrap();
        store
            .set_night_watch_configuration(
                &NightWatchConfiguration::new(false, "UTC", start, end).unwrap(),
            )
            .unwrap();
        at - at.rem_euclid(60) + hours * HOUR
    }

    #[test]
    fn a_card_queen_leaves_past_her_limit_is_handed_to_the_operator() {
        let hive = hive();
        hive.store.set_queen_grants(true, 10).unwrap();
        let task = review(&hive, "Release the shop");
        let filed = hive
            .store
            .create_command_request(&card(hive.worker, task), &[])
            .unwrap();
        let limit = filed.created_at + 30 * 60;
        assert_eq!(
            hive.store.next_queen_card_limit(filed.created_at).unwrap(),
            Some(limit),
            "the coordinator wakes when her limit passes"
        );

        assert_eq!(hive.store.hand_late_queen_cards_on(limit - 1).unwrap(), 0);
        assert!(
            hive.store
                .get_decision_request(filed.id)
                .unwrap()
                .awaiting_queen,
            "hers for 30 minutes by day"
        );
        assert!(!card_in_needs_you(&hive.store, filed.id, limit - 1));

        assert_eq!(hive.store.hand_late_queen_cards_on(limit).unwrap(), 1);
        let handed = hive.store.get_decision_request(filed.id).unwrap();
        assert!(!handed.awaiting_queen);
        assert_eq!(
            handed.queen_handoff_reason.as_deref(),
            Some(
                "Queen's limit passed: 30 minutes for a card filed by day, and she had not answered it. Swarm handed it to you (ADR 0249)."
            )
        );
        assert!(card_in_needs_you(&hive.store, filed.id, limit));
        assert_eq!(
            hive.store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Operator
        );
        match hive
            .store
            .grant_command_as_queen(hive.queen, filed.id, "Reviewed.")
        {
            Err(TaskStoreError::QueenGrantRefused(why)) => {
                assert!(why.contains("your limit on this card passed"), "{why}");
            }
            other => panic!("Queen may not grant a card that is the operator's: {other:?}"),
        }

        assert_eq!(
            hive.store.hand_late_queen_cards_on(limit + HOUR).unwrap(),
            0,
            "handed on once"
        );
        assert_eq!(hive.store.next_queen_card_limit(limit).unwrap(), None);
    }

    #[test]
    fn a_card_filed_at_night_waits_two_hours() {
        let hive = hive();
        hive.store.set_queen_grants(true, 10).unwrap();
        let task = review(&hive, "Release the shop");
        let filed = hive
            .store
            .create_command_request(&card(hive.worker, task), &[])
            .unwrap();
        night_around(&hive.store, filed.created_at, 9);
        let limit = filed.created_at + 2 * HOUR;
        assert_eq!(hive.store.hand_late_queen_cards_on(limit - 1).unwrap(), 0);
        assert_eq!(hive.store.hand_late_queen_cards_on(limit).unwrap(), 1);
        assert!(
            hive.store
                .get_decision_request(filed.id)
                .unwrap()
                .queen_handoff_reason
                .unwrap()
                .contains("2 hours for a card filed at night")
        );
    }

    /// A review is late two hours after it became hers by a move, and
    /// nothing of hers short of a move restarts that: not a message, not a
    /// receipt (ADR 0304).
    #[test]
    fn a_review_queen_leaves_unmoved_is_in_needs_you_until_she_moves_it() {
        let hive = hive();
        let task = review(&hive, "Check the shop's copy");
        let moved = entered_review(&hive.store, task);

        assert!(late(&hive.store, moved + 2 * HOUR - 1).is_empty());
        assert_eq!(
            late(&hive.store, moved + 2 * HOUR),
            vec![(task, "review".to_owned(), moved + 2 * HOUR)]
        );
        let wait = hive
            .store
            .operator_waits(moved + 2 * HOUR)
            .unwrap()
            .remove(0);
        assert!(
            wait.needs
                .starts_with("Queen has left this review untouched past her limit, "),
            "{}",
            wait.needs
        );
        assert_eq!(wait.waiting_since, moved);
        assert_eq!(wait.worker_name.as_deref(), Some("Shop"));
        let key = format!("queen-late:{task}:{moved}");
        assert!(needs_you(&hive.store, moved + 2 * HOUR).contains(&key));

        hive.store
            .send_task_message(
                task,
                MessageEnd::queen(),
                MessageEnd::worker(hive.worker),
                "Which SHA did the check run on?",
                moved + HOUR,
            )
            .unwrap();
        hive.store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO task_activity (task_id, kind, to_state, note, actor_kind, actor_id, occurred_at)
                 VALUES (?1, 'corrected', 'review', 'Queen review (receipt): read the handoff.', 'worker', ?2, ?3)",
                rusqlite::params![task.to_string(), hive.queen.to_string(), moved + HOUR],
            )
            .unwrap();
        assert_eq!(
            late(&hive.store, moved + 2 * HOUR),
            vec![(task, "review".to_owned(), moved + 2 * HOUR)],
            "her message and her receipt are not moves"
        );
        assert!(needs_you(&hive.store, moved + 2 * HOUR).contains(&key));

        hive.store
            .transition_task(task, TaskState::AwaitingRelease)
            .unwrap();
        assert!(
            late(&hive.store, moved + 9 * HOUR).is_empty(),
            "once it moves it is not hers"
        );
    }

    /// Queen's review names a review of hers from half her limit, with when
    /// it goes to the operator, until she moves it (ADR 0304).
    #[test]
    fn queen_is_reminded_of_a_review_at_half_her_limit() {
        let hive = hive();
        let task = review(&hive, "Check the shop's copy");
        let moved = entered_review(&hive.store, task);
        assert!(
            hive.store
                .queen_reviews_near_limit(moved + HOUR - 1)
                .unwrap()
                .is_empty()
        );
        let near = hive.store.queen_reviews_near_limit(moved + HOUR).unwrap();
        assert_eq!(
            near,
            vec![QueenReviewNearLimit {
                task_id: task,
                title: "Check the shop's copy".to_owned(),
                hers_since: moved,
                due_at: moved + 2 * HOUR,
            }]
        );
        assert_eq!(
            hive.store
                .queen_reviews_near_limit(moved + 3 * HOUR)
                .unwrap()
                .len(),
            1,
            "still named once it is the operator's too"
        );
        let draft = hive
            .store
            .create_task("Route the shop's ticket", "/workspace/shop")
            .unwrap()
            .id;
        assert!(
            !hive
                .store
                .queen_reviews_near_limit(moved + 3 * HOUR)
                .unwrap()
                .iter()
                .any(|near| near.task_id == draft),
            "drafts keep their own rule"
        );
        hive.store
            .transition_task(task, TaskState::AwaitingRelease)
            .unwrap();
        assert!(
            hive.store
                .queen_reviews_near_limit(moved + 3 * HOUR)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_draft_is_hers_from_its_last_change() {
        let hive = hive();
        let draft = hive
            .store
            .create_task("Route the shop's ticket", "/workspace/shop")
            .unwrap()
            .id;
        let filed = changed_at(&hive.store, draft);
        assert_eq!(
            late(&hive.store, filed + 2 * HOUR),
            vec![(draft, "draft".to_owned(), filed + 2 * HOUR)]
        );
    }

    #[test]
    fn work_behind_a_hold_is_hers_only_from_when_it_lifts() {
        let hive = hive();
        let upstream = hive
            .store
            .create_task("Write the seed", "/workspace/api")
            .unwrap()
            .id;
        hive.store
            .transition_task(upstream, TaskState::Ready)
            .unwrap();
        let task = review(&hive, "Spell the choir page");
        let moved = changed_at(&hive.store, task);
        hive.store
            .add_task_prerequisite(
                task,
                upstream,
                "It needs the seed first.",
                &TaskActivityActor::operator(),
                moved,
            )
            .unwrap();
        assert!(
            late(&hive.store, moved + 30 * HOUR).is_empty(),
            "behind work that can still finish, it is not hers"
        );

        let returned = review(&hive, "Spell the donate page");
        hive.store
            .return_review_to_worker_on_build(returned, "Run the check on main.", moved, None)
            .unwrap();
        assert!(
            !late(&hive.store, moved + 30 * HOUR)
                .iter()
                .any(|(id, _, _)| *id == returned),
            "a review she handed back is its worker's"
        );

        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET updated_at = updated_at - ?2 WHERE id = ?1",
                rusqlite::params![task.to_string(), 10 * HOUR],
            )
            .unwrap();
        hive.store
            .transition_task(upstream, TaskState::Abandoned)
            .unwrap();
        let lifted = changed_at(&hive.store, upstream);
        assert!(
            late(&hive.store, lifted + 2 * HOUR - 1).is_empty(),
            "its limit counts from the hold lifting, not from its move to Review"
        );
        assert_eq!(
            late(&hive.store, lifted + 2 * HOUR),
            vec![(task, "review".to_owned(), lifted + 2 * HOUR)]
        );
    }

    #[test]
    fn at_night_a_review_is_late_an_hour_after_the_night_ends() {
        let hive = hive();
        let task = review(&hive, "Check the shop's copy");
        let moved = entered_review(&hive.store, task);
        let night_ends = night_around(&hive.store, moved, 3);
        assert!(
            late(&hive.store, night_ends + HOUR - 1).is_empty(),
            "untouched through the night is not late yet"
        );
        assert_eq!(
            late(&hive.store, night_ends + HOUR),
            vec![(task, "review".to_owned(), night_ends + HOUR)]
        );
    }
}
