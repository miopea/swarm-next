use std::str::FromStr;

use rusqlite::{OptionalExtension, params};
use swarm_domain::{
    ControlRoomEventKind, PresenceMode, QueenActionClass, QueenAutomationOutcome,
    QueenAutomationState, QueenAutomationStatus, QueenAutomationTrigger, TaskId, TaskState,
    WorkerId, WorkerSessionId,
};
use uuid::Uuid;

use super::{
    QUEEN_DELIVERY_SESSION_SCHEMA_VERSION, TaskStore, TaskStoreError,
    events::insert_control_room_event,
};
use crate::{
    orchestration::queen_autonomy_policy_from_connection,
    presence::operator_presence_from_connection,
};

const MAX_AUTOMATION_ATTEMPTS: i64 = 3;
/// How long a verdict on an unchanged board stands before Queen looks again.
///
/// Bounds the cost of re-reading: at worst four runs an hour, against a Hive
/// that otherwise stops until a human notices. Only applies while there is
/// actionable work, so a genuinely empty board stays quiet.
const RECHECK_UNCHANGED_BOARD_SECONDS: i64 = 15 * 60;
const MAX_FINGERPRINT_TASKS: i64 = 256;
const MAX_FINGERPRINT_MESSAGE_DELIVERIES: i64 = 64;
/// How many entries she is remembered to have seen, newest first (ADR 0320).
/// Her list held 11 to 16 on 2026-12-18; what has gone for good falls off.
const MAX_REMEMBERED_ENTRIES: usize = 1024;
const RUN_TIMEOUT_SECONDS: i64 = 60 * 60;
/// How long an unsettleable uncertain run blocks automation before it is
/// abandoned in favour of a fresh one.
///
/// Long enough that settling and resuming — both of which are exact — get their
/// chance first, and short enough that a night does not die on one restart.
const ABANDON_UNSETTLED_UNCERTAIN_SECONDS: i64 = 30 * 60;

/// When each of Queen's paced queues started waiting, where anything waits.
///
/// Five-minute pacing gives Queen's terminal one write per pause, and the first
/// queue to write in a pass takes it. Outcome reports and review runs could
/// take turns for an hour while a worker's message waited behind both. These
/// say which queue has waited longest, so it goes first (ADR 0173).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QueenPacedWaits {
    pub oldest_message: Option<i64>,
    pub oldest_outcome: Option<i64>,
    pub review_requested_at: Option<i64>,
}

impl QueenPacedWaits {
    /// A worker's message has waited longer than any outcome report. Equal is
    /// not longer, so outcomes keep their place on a tie.
    #[must_use]
    pub fn messages_before_outcomes(&self) -> bool {
        matches!(
            (self.oldest_message, self.oldest_outcome),
            (Some(message), Some(outcome)) if message < outcome
        )
    }

    /// A worker's message has waited longer than the queued review, so the
    /// review does not go ahead of it even after yielding once.
    #[must_use]
    pub fn message_before_review(&self) -> bool {
        matches!(
            (self.oldest_message, self.review_requested_at),
            (Some(message), Some(review)) if message < review
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueenAutomationDelivery {
    pub run_id: String,
    pub session_id: WorkerSessionId,
    /// Queen herself. Carried so that a refusal recorded against this delivery
    /// can name the worker the operator has to go and look at — a held item
    /// with no worker on it renders as a sentence with nothing to open.
    pub worker_id: WorkerId,
    pub trigger: QueenAutomationTrigger,
    pub actionable_count: usize,
    pub presence: PresenceMode,
    /// What on her list is new to her (ADR 0328), for the log: none on a
    /// recheck of an unchanged list, or when the operator asked for the run.
    pub woke_for: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueenAutomationFailure {
    Retryable,
    Uncertain,
}

/// Why a finish call did not close the run, so the caller is told which of
/// those it was rather than that no run exists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QueenAutomationFinish {
    Closed(QueenAutomationOutcome),
    /// The run is the current one, but its marker is in a state the finish does
    /// not cover — already completed, or still queued or delivering.
    WrongState {
        state: String,
    },
    /// A different run is current. The caller is holding an id from an earlier
    /// turn, which is the shape a stale prompt in scrollback produces.
    DifferentRun {
        current: String,
    },
    /// No run has ever been recorded.
    NoRun,
}

impl TaskStore {
    /// Explain an exhausted continuation budget only with current idle evidence.
    /// This is a read, not a new attempt, a completion, or an operator decision.
    ///
    /// # Errors
    /// Returns an error when current run authority cannot be read.
    pub fn idle_queen_review_budget_exhausted(
        &self,
        run_id: &str,
        session_id: WorkerSessionId,
        observation: swarm_domain::QueenReviewContinuationObservation,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        if !observation.permits_continuation() {
            return Ok(false);
        }
        self.queen_review_continuation_budget_exhausted(run_id, session_id, now)
    }

    /// Cheap eligibility check before obtaining terminal evidence. This does not
    /// prove Queen is idle; callers must recheck after observing the terminal.
    ///
    /// # Errors
    /// Returns an error when current run authority cannot be read.
    pub fn queen_review_continuation_budget_exhausted(
        &self,
        run_id: &str,
        session_id: WorkerSessionId,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        Ok(self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM queen_automation automation
             JOIN worker_sessions session ON session.session_id=automation.delivery_session_id
             JOIN worker_profiles queen ON queen.id=session.worker_id AND queen.role='queen'
             WHERE automation.id=1 AND automation.run_id=?1 AND automation.state='running'
               AND automation.delivery_session_id=?2 AND session.ended_at IS NULL
               AND automation.enabled=1 AND automation.attempts >= ?4
               AND NOT EXISTS (SELECT 1 FROM worker_engagements engagement
                   WHERE engagement.worker_id=queen.id AND engagement.expires_at > ?3)
               AND NOT EXISTS (SELECT 1 FROM local_federation_steward_takeover_leases lease
                   WHERE lease.state='active' AND lease.expires_at > ?3))",
            params![run_id, session_id.to_string(), now, MAX_AUTOMATION_ATTEMPTS],
            |row| row.get(0),
        )?)
    }

    /// Queue a continuation of the exact delivered run after a fresh idle
    /// observation. Reuses the existing bounded delivery-attempt budget and
    /// receipts. It never resets context, grants authority or starts a new run.
    ///
    /// # Errors
    /// Returns an error if durable ownership cannot be checked atomically.
    pub fn continue_idle_queen_review(
        &self,
        run_id: &str,
        session_id: WorkerSessionId,
        observation: swarm_domain::QueenReviewContinuationObservation,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        if !observation.permits_continuation() {
            return Ok(false);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE queen_automation SET state='queued', updated_at=?3
             WHERE id=1 AND run_id=?1 AND state='running'
               AND delivery_session_id=?2 AND delivered_at IS NOT NULL
               AND enabled=1 AND attempts < ?4
               AND EXISTS (SELECT 1 FROM worker_sessions session
                   JOIN worker_profiles queen ON queen.id=session.worker_id AND queen.role='queen'
                   WHERE session.session_id=?2 AND session.ended_at IS NULL
                     AND NOT EXISTS (SELECT 1 FROM worker_engagements engagement
                         WHERE engagement.worker_id=queen.id AND engagement.expires_at > ?3))
               AND NOT EXISTS (SELECT 1 FROM local_federation_steward_takeover_leases lease
                   WHERE lease.state='active' AND lease.expires_at > ?3)",
            params![run_id, session_id.to_string(), now, MAX_AUTOMATION_ATTEMPTS],
        )? == 1;
        if changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Read the unfinished delivered review without expiring, requeuing or
    /// otherwise advancing it. Provider compaction is not a lifecycle event.
    ///
    /// # Errors
    /// Returns an error if the durable run/session identity cannot be read.
    pub fn unfinished_queen_review(
        &self,
    ) -> Result<Option<(String, WorkerSessionId)>, TaskStoreError> {
        let row = self
            .connection()?
            .query_row(
                "SELECT run_id, delivery_session_id FROM queen_automation
             WHERE id = 1 AND (state IN ('running', 'uncertain')
                 OR (state IN ('queued','delivering') AND delivered_at IS NOT NULL))
               AND run_id IS NOT NULL AND delivery_session_id IS NOT NULL",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        row.map(|(run_id, session)| {
            WorkerSessionId::from_str(&session)
                .map(|session| (run_id, session))
                .map_err(|_| TaskStoreError::Sql(rusqlite::Error::InvalidQuery))
        })
        .transpose()
    }

    /// When each of Queen's paced queues started waiting for her live terminal
    /// (ADR 0173).
    ///
    /// Ordering evidence, like the yield below, never delivery permission. A
    /// queue whose oldest item is held for its own reason can be put first in a
    /// pass and write nothing, so it cannot block the others. Outcomes date from
    /// the report that raised them. Each counts only while Queen could take it:
    /// a message queued, not superseded, its task not removed; an outcome
    /// queued with its task still in the state it reports, as the claim
    /// requires; and nobody engaged in her terminal.
    ///
    /// ⚠️ An outcome whose task has moved on is never claimed. Counted, it put
    /// outcomes first in every pass for good: on 2026-12-06 one from 04:51 let
    /// newer outcomes take Queen's every write while her messages and review
    /// waited from 19:01.
    ///
    /// # Errors
    /// Returns an error when the queues cannot be read.
    pub fn queen_paced_waits(&self, now: i64) -> Result<QueenPacedWaits, TaskStoreError> {
        Ok(self
            .connection()?
            .query_row(
                "SELECT
                   (SELECT MIN(m.created_at) FROM task_messages m
                      JOIN task_message_deliveries d ON d.message_id = m.id
                      JOIN tasks t ON t.id = m.task_id AND t.removed_at IS NULL
                      WHERE m.recipient = 'queen' AND m.delivered_at IS NULL
                        AND d.state = 'queued' AND d.superseded = 0
                        AND NOT EXISTS(SELECT 1 FROM worker_engagements e
                            WHERE e.worker_id = queen.id AND e.expires_at > ?1)),
                   (SELECT MIN(a.occurred_at) FROM task_outcome_deliveries o
                      JOIN tasks t ON t.id = o.task_id AND t.state = o.target_state
                      JOIN task_activity a ON a.sequence = o.activity_sequence
                      WHERE o.recipient_worker_id = queen.id AND o.state = 'queued'
                        AND NOT EXISTS(SELECT 1 FROM worker_engagements e
                            WHERE e.worker_id = queen.id AND e.expires_at > ?1)),
                   (SELECT requested_at FROM queen_automation WHERE id = 1 AND state = 'queued')
                 FROM worker_profiles queen
                 JOIN worker_sessions session
                   ON session.worker_id = queen.id AND session.ended_at IS NULL
                 WHERE queen.role = 'queen'
                 LIMIT 1",
                [now],
                |row| {
                    Ok(QueenPacedWaits {
                        oldest_message: row.get(0)?,
                        oldest_outcome: row.get(1)?,
                        review_requested_at: row.get(2)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    /// A queued review that has already yielded to a confirmed delivery gets
    /// first consideration next pass. This is ordering, not delivery permission:
    /// cooldown, engagement, provider, and terminal guards still apply.
    ///
    /// # Errors
    /// Returns an error when the durable run/session evidence cannot be read.
    pub fn queen_review_has_yielded_to_delivery(&self) -> Result<bool, TaskStoreError> {
        Ok(self.connection()?.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM queen_automation automation
                JOIN worker_profiles queen ON queen.role = 'queen'
                JOIN worker_sessions session ON session.worker_id = queen.id
                WHERE automation.id = 1 AND automation.state = 'queued'
                  AND session.ended_at IS NULL
                  AND session.last_coordination_delivery_at >= automation.requested_at
            )",
            [],
            |row| row.get(0),
        )?)
    }

    /// Returns bounded, content-free automation state for the operator UI.
    ///
    /// # Errors
    /// Returns an error when automation state or actionable task evidence is unavailable.
    pub fn queen_automation_status(
        &self,
        now: i64,
    ) -> Result<QueenAutomationStatus, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        expire_stale_run(&transaction, now)?;
        resume_run_delivered_to_an_ended_queen_session(&transaction, now)?;
        abandon_unsettled_uncertain_run(&transaction, now)?;
        let (_, actionable_count) = actionable_fingerprint(&transaction, now)?;
        let row = transaction.query_row(
            "SELECT enabled, state, run_id, trigger, attempts, requested_at,
                    delivered_at, finished_at, outcome
             FROM queen_automation WHERE id = 1",
            [],
            |row| {
                let state = QueenAutomationState::from_str(&row.get::<_, String>(1)?)
                    .map_err(|()| rusqlite::Error::InvalidQuery)?;
                let trigger = row
                    .get::<_, Option<String>>(3)?
                    .map(|value| {
                        QueenAutomationTrigger::from_str(&value)
                            .map_err(|()| rusqlite::Error::InvalidQuery)
                    })
                    .transpose()?;
                let outcome = row
                    .get::<_, Option<String>>(8)?
                    .map(|value| parse_outcome(&value))
                    .transpose()?;
                Ok((
                    row.get::<_, bool>(0)?,
                    state,
                    row.get(2)?,
                    trigger,
                    row.get::<_, i64>(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    outcome,
                ))
            },
        )?;
        let waiting_reason = waiting_reason(&transaction, row.1, now)?;
        let queen_owned_count = queen_owned_count(&transaction)?;
        transaction.commit()?;
        Ok(QueenAutomationStatus {
            enabled: row.0,
            state: row.1,
            run_id: row.2,
            trigger: row.3,
            actionable_count,
            queen_owned_count: Some(queen_owned_count),
            attempts: usize::try_from(row.4).unwrap_or_default(),
            requested_at: row.5,
            delivered_at: row.6,
            finished_at: row.7,
            outcome: row.8,
            waiting_reason,
        })
    }

    /// Enables or disables future automatic Queen reviews without interrupting a running turn.
    ///
    /// # Errors
    /// Returns an error when the preference or resulting durable status cannot be stored.
    pub fn set_queen_automation_enabled(
        &self,
        enabled: bool,
        now: i64,
    ) -> Result<QueenAutomationStatus, TaskStoreError> {
        let connection = self.connection()?;
        connection.execute(
            "UPDATE queen_automation SET enabled = ?1, updated_at = ?2,
                 state = CASE WHEN ?1 = 0 AND state = 'queued' AND delivered_at IS NULL THEN 'idle' ELSE state END,
                 run_id = CASE WHEN ?1 = 0 AND state = 'queued' AND delivered_at IS NULL THEN NULL ELSE run_id END,
                 pending_fingerprint = CASE WHEN ?1 = 0 AND state = 'queued' AND delivered_at IS NULL THEN NULL ELSE pending_fingerprint END
             WHERE id = 1",
            params![enabled, now],
        )?;
        drop(connection);
        if enabled {
            self.observe_queen_automation(now)?;
        }
        self.queen_automation_status(now)
    }

    /// Ensures an operator-requested review exists, reusing an in-flight review.
    ///
    /// # Errors
    /// Returns an error when the request cannot be stored atomically.
    pub fn request_queen_automation_run(
        &self,
        now: i64,
    ) -> Result<QueenAutomationStatus, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        expire_stale_run(&transaction, now)?;
        resume_run_delivered_to_an_ended_queen_session(&transaction, now)?;
        abandon_unsettled_uncertain_run(&transaction, now)?;
        let state: String = transaction.query_row(
            "SELECT state FROM queen_automation WHERE id = 1",
            [],
            |row| row.get(0),
        )?;
        if matches!(state.as_str(), "queued" | "delivering" | "running") {
            // A run-now request joins existing work. Its adapter still invokes
            // guarded delivery, so a queued review can advance without resetting
            // its identity, receipts, attempt budget, or operator safety holds.
            transaction.commit()?;
            drop(connection);
            return self.queen_automation_status(now);
        }
        if state == "uncertain" {
            let changed = transaction.execute(
                "UPDATE queen_automation
                 SET state = 'queued', trigger = 'manual', attempts = 0,
                     attempted_at = NULL, delivered_at = NULL, finished_at = NULL,
                     outcome = NULL, updated_at = ?1
                 WHERE id = 1 AND state = 'uncertain' AND run_id IS NOT NULL",
                [now],
            )?;
            if changed != 1 {
                return Err(TaskStoreError::IntegrityFailure(
                    "uncertain Queen automation review could not be resumed".into(),
                ));
            }
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
            transaction.commit()?;
            drop(connection);
            return self.queen_automation_status(now);
        }
        let (fingerprint, _) = actionable_fingerprint(&transaction, now)?;
        queue_run(
            &transaction,
            &fingerprint,
            QueenAutomationTrigger::Manual,
            now,
        )?;
        transaction.commit()?;
        drop(connection);
        self.queen_automation_status(now)
    }

    /// Detects a changed actionable queue and creates at most one durable review request.
    ///
    /// # Errors
    /// Returns an error when task evidence cannot be read or the new request cannot be stored.
    pub fn observe_queen_automation(&self, now: i64) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        expire_stale_run(&transaction, now)?;
        resume_run_delivered_to_an_ended_queen_session(&transaction, now)?;
        abandon_unsettled_uncertain_run(&transaction, now)?;
        let (fingerprint, count) = actionable_fingerprint(&transaction, now)?;
        let (enabled, state, delivered, finished_at): (bool, String, String, Option<i64>) =
            transaction.query_row(
                "SELECT enabled, state, delivered_fingerprint, finished_at
                 FROM queen_automation WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
        // "I already looked at this" expires.
        //
        // The fingerprint gate stops Queen re-reading an unchanged board on
        // every tick, which is right. What it also did was make a no_action
        // verdict permanent: the board only changes when somebody acts on it,
        // and Queen is who acts, so a Hive holding work she declined once sat
        // still indefinitely. Measured 2026-08-24: she ran at 01:30, returned
        // no_action, and was still idle at 01:49 with 22 tasks ready, 3 in
        // review and several workers doing nothing.
        //
        // Judgement is not a pure function of the board. Workers finish, a
        // review becomes answerable, her own tools change — none of which move
        // the fingerprint. So an unchanged board is worth another look after a
        // while, and only while there is something actionable to look at.
        let looked_recently = finished_at
            .is_some_and(|finished| now.saturating_sub(finished) < RECHECK_UNCHANGED_BOARD_SECONDS);
        let in_flight = matches!(
            state.as_str(),
            "queued" | "delivering" | "running" | "uncertain"
        );
        let queued = enabled
            && count > 0
            && !in_flight
            && (!looked_recently || holds_something_new(&fingerprint, &delivered));
        if queued {
            queue_run(
                &transaction,
                &fingerprint,
                QueenAutomationTrigger::ActionableWork,
                now,
            )?;
        }
        transaction.commit()?;
        Ok(queued)
    }

    /// Records that Queen has a task as her own move has just left it, so it
    /// does not wake her (ADR 0328): a draft she makes Ready for a worker that
    /// is asleep comes straight back to her list, and the answer to her call
    /// has told her so.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn queen_has_seen_her_move(
        &self,
        task: TaskId,
        state: TaskState,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        mark_given(&transaction, &task.to_string(), state, now)?;
        transaction.commit()?;
        Ok(())
    }

    /// Whether a review is queued for Queen and not yet delivered (ADR 0234).
    ///
    /// Read-only, like `queen_rotation_hold`: compaction asks on its way past
    /// and must not move automation state.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn queen_review_queued(&self) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        Ok(connection
            .query_row(
                "SELECT state = 'queued' FROM queen_automation WHERE id = 1",
                [],
                |row| row.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Atomically claims the queued review only when Queen is running and no human or Steward owns her attention.
    ///
    /// # Errors
    /// Returns an error when durable authority or Queen session state cannot be read or updated.
    pub fn claim_queen_automation(
        &self,
        now: i64,
    ) -> Result<Option<QueenAutomationDelivery>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        expire_stale_run(&transaction, now)?;
        resume_run_delivered_to_an_ended_queen_session(&transaction, now)?;
        abandon_unsettled_uncertain_run(&transaction, now)?;
        let candidate = transaction.query_row(
            "SELECT automation.run_id, session.session_id, automation.trigger, automation.actionable_count, queen.id
             FROM queen_automation automation
             JOIN worker_profiles queen ON queen.role = 'queen'
             JOIN worker_sessions session ON session.worker_id = queen.id AND session.ended_at IS NULL
             WHERE automation.id = 1 AND automation.state = 'queued' AND automation.attempts < ?1
               AND (automation.enabled = 1 OR automation.delivered_at IS NULL)
               AND NOT EXISTS (SELECT 1 FROM worker_engagements engagement WHERE engagement.worker_id = queen.id AND engagement.expires_at > ?2)
               AND NOT EXISTS (SELECT 1 FROM local_federation_steward_takeover_leases lease WHERE lease.state = 'active' AND lease.expires_at > ?2)
             ORDER BY session.started_at DESC LIMIT 1",
            params![MAX_AUTOMATION_ATTEMPTS, now],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, i64>(3)?, row.get::<_, String>(4)?)),
        ).optional()?;
        let Some((run_id, session_id, trigger, queued_count, queen_id)) = candidate else {
            transaction.commit()?;
            return Ok(None);
        };
        // The board as it is now, not as it was when the run was queued.
        //
        // A run waits queued until Queen is running and nobody else owns her
        // attention, which can be a long time: the run that prompted this was
        // requested at 21:14 and delivered at 15:20 the next day. The prompt
        // carried the count from queue time, so it told her to review four
        // records when one had been completed hours earlier and another was an
        // attention false positive that had since been fixed. She was sent to
        // look at yesterday's queue.
        let count = actionable_count(&transaction, now)?;
        let (fingerprint, _) = actionable_fingerprint(&transaction, now)?;
        let looked_at: String = transaction.query_row(
            "SELECT delivered_fingerprint FROM queen_automation WHERE id = 1",
            [],
            |row| row.get(0),
        )?;
        let seen = remembered(&fingerprint, &looked_at);
        // A manual run is the operator asking, and an empty board is not a
        // reason to refuse them: they may want her to look at something Swarm
        // does not count as actionable. Only a run this Hive queued by itself
        // is abandoned when what triggered it is gone.
        if count == 0 && trigger != QueenAutomationTrigger::Manual.to_string() {
            // Everything actionable was handled while this waited. Waking Queen
            // to review nothing is the "she says she is buzzing and her terminal
            // is idle" complaint, so the run closes itself instead. Recorded as
            // a real outcome rather than discarded: it did finish, and the
            // fingerprint it finishes on is the empty board it actually found.
            close_unneeded_run(&transaction, &run_id, Some(now), &seen, 0, now)?;
            transaction.commit()?;
            return Ok(None);
        }
        // What woke her has gone, or she has been given it another way since
        // (ADR 0328), and nothing she has not looked at came in its place: a
        // draft filed and routed within two seconds woke her 24 seconds
        // later, for a run she closed in four (ADR 0312). The run
        // closes itself, unless the unchanged-board recheck is due anyway. It
        // does not count as a look, so the recheck keeps its time.
        let last_look: Option<i64> = transaction.query_row(
            "SELECT MAX(finished_at) FROM queen_run_history",
            [],
            |row| row.get(0),
        )?;
        if trigger != QueenAutomationTrigger::Manual.to_string()
            && !holds_something_new(&fingerprint, &looked_at)
            && last_look
                .is_some_and(|looked| now.saturating_sub(looked) < RECHECK_UNCHANGED_BOARD_SECONDS)
        {
            close_unneeded_run(&transaction, &run_id, last_look, &seen, count, now)?;
            transaction.commit()?;
            return Ok(None);
        }
        let changed = transaction.execute(
            "UPDATE queen_automation SET state = 'delivering', attempts = attempts + 1,
                 attempted_at = ?2, delivery_session_id = ?3,
                 actionable_count = ?4, pending_fingerprint = ?5, updated_at = ?2
             WHERE id = 1 AND run_id = ?1 AND state = 'queued'",
            params![run_id, now, session_id, count, fingerprint],
        )?;
        if changed != 1 {
            return Err(TaskStoreError::IntegrityFailure(
                "Queen automation claim lost atomic ownership".into(),
            ));
        }
        let woke_for = unseen(&fingerprint, &looked_at)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let presence = operator_presence_from_connection(&transaction, now)?.mode;
        // Internal delivery ownership does not mean Queen accepted the work.
        // Still publish a changed board count while a run was waiting.
        if count != queued_count {
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(Some(QueenAutomationDelivery {
            run_id,
            session_id: session_id.parse().map_err(|_| {
                TaskStoreError::IntegrityFailure("invalid Queen automation session".into())
            })?,
            worker_id: queen_id
                .parse()
                .map_err(|_| TaskStoreError::IntegrityFailure("invalid Queen worker id".into()))?,
            trigger: QueenAutomationTrigger::from_str(&trigger).map_err(|()| {
                TaskStoreError::IntegrityFailure("invalid Queen automation trigger".into())
            })?,
            actionable_count: usize::try_from(count).unwrap_or_default(),
            presence,
            woke_for,
        }))
    }

    /// Records that the exact claimed prompt reached Queen and is now running.
    ///
    /// # Errors
    /// Returns an error when the delivery marker cannot be updated atomically.
    pub fn complete_queen_automation_delivery(
        &self,
        run_id: &str,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        self.finish_delivery(run_id, now, None)
    }

    /// The run and session of an uncertain delivery whose terminal is still
    /// live, so the delivery can be checked rather than waited on.
    ///
    /// Returns nothing when no run is uncertain, or when the session it was
    /// written to has ended — that case is already resumed on its own, because
    /// a terminal that no longer exists cannot be read.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable or holds an invalid ID.
    pub fn uncertain_queen_delivery(
        &self,
    ) -> Result<Option<(String, WorkerSessionId)>, TaskStoreError> {
        let connection = self.connection()?;
        let row = connection
            .query_row(
                "SELECT a.run_id, a.delivery_session_id
                 FROM queen_automation a
                 JOIN worker_sessions s ON s.session_id = a.delivery_session_id
                     AND s.ended_at IS NULL
                 WHERE a.id = 1 AND a.state = 'uncertain' AND a.run_id IS NOT NULL",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        row.map(|(run_id, session)| {
            WorkerSessionId::from_str(&session)
                .map(|session| (run_id, session))
                .map_err(|_| TaskStoreError::Sql(rusqlite::Error::InvalidQuery))
        })
        .transpose()
    }

    /// Resolves an uncertain run whose delivery is now known to have landed.
    ///
    /// Uncertainty here means Swarm could not *confirm* the review reached
    /// Queen, not that it failed. The prompt carries the run id, so finding it
    /// in the terminal it was written to settles the question: Queen has it and
    /// can finish the run herself.
    ///
    /// Keyed on the exact run and the exact session it was delivered to, so a
    /// marker from an older run in the same scrollback cannot resolve a newer
    /// one.
    ///
    /// # Errors
    /// Returns an error when the delivery marker cannot be updated atomically.
    pub fn confirm_queen_automation_delivered(
        &self,
        run_id: &str,
        session_id: WorkerSessionId,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE queen_automation
             SET state = 'running', delivered_at = COALESCE(delivered_at, ?3), updated_at = ?3
             WHERE id = 1 AND run_id = ?1 AND state = 'uncertain'
               AND delivery_session_id = ?2",
            params![run_id, session_id.to_string(), now],
        )? == 1;
        if changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Records a bounded retryable or uncertain prompt-delivery failure.
    ///
    /// # Errors
    /// Returns an error when the delivery marker cannot be updated atomically.
    pub fn fail_queen_automation_delivery(
        &self,
        run_id: &str,
        now: i64,
        failure: QueenAutomationFailure,
    ) -> Result<bool, TaskStoreError> {
        self.finish_delivery(run_id, now, Some(failure))
    }

    /// Returns a claimed Queen prompt to its durable queue without consuming
    /// an attempt when the provider is waiting for operator input.
    ///
    /// # Errors
    /// Returns an error when the exact delivery marker cannot be updated.
    pub fn defer_queen_automation_delivery(
        &self,
        run_id: &str,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE queen_automation
             SET state = 'queued', attempts = MAX(attempts - 1, 0), updated_at = ?2
             WHERE id = 1 AND run_id = ?1 AND state = 'delivering'",
            params![run_id, now],
        )? == 1;
        // The same review remains pending; the refusal owner publishes any
        // changed blocker. Rechecking it must not refresh the whole Hive.
        transaction.commit()?;
        Ok(changed)
    }

    fn finish_delivery(
        &self,
        run_id: &str,
        now: i64,
        failure: Option<QueenAutomationFailure>,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let next = match failure {
            None => "running",
            Some(QueenAutomationFailure::Uncertain) => "uncertain",
            Some(QueenAutomationFailure::Retryable) => {
                let attempts: i64 = transaction.query_row("SELECT attempts FROM queen_automation WHERE id = 1 AND run_id = ?1 AND state = 'delivering'", [run_id], |row| row.get(0))?;
                if attempts >= MAX_AUTOMATION_ATTEMPTS {
                    "uncertain"
                } else {
                    "queued"
                }
            }
        };
        let changed = transaction.execute(
            "UPDATE queen_automation SET state = ?2, delivered_at = CASE WHEN ?2 = 'running' THEN ?3 ELSE delivered_at END,
                 updated_at = ?3 WHERE id = 1 AND run_id = ?1 AND state = 'delivering'",
            params![run_id, next, now],
        )? == 1;
        if changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Closes the exact automation turn from Queen's authenticated MCP identity.
    ///
    /// # Errors
    /// Returns an error when the exact running marker cannot be read or updated.
    pub fn finish_queen_automation_run(
        &self,
        run_id: &str,
        outcome: QueenAutomationOutcome,
        now: i64,
    ) -> Result<QueenAutomationFinish, TaskStoreError> {
        self.finish_queen_automation_run_with_recovery(run_id, outcome, now, &[], true, None)
    }

    /// Finish using fresh recovery observations; absent facts cannot cover stalls.
    ///
    /// # Errors
    /// Propagates persistence failure without certifying recovery or queue clearance.
    pub fn finish_queen_automation_run_with_recovery(
        &self,
        run_id: &str,
        outcome: QueenAutomationOutcome,
        now: i64,
        observations: &[swarm_domain::QueenRecoveryFacts],
        observations_complete: bool,
        finished_on_build: Option<&str>,
    ) -> Result<QueenAutomationFinish, TaskStoreError> {
        let requested_outcome = outcome;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        // "I need the operator" is a claim about something they can act on, so
        // it only holds while something is actually waiting for them. Queen
        // reported it with no pending request of her own and the control room
        // then said she had "filed a request and stopped" when she had filed
        // nothing — a card with nothing behind it, which came back on every run
        // and could not be resolved by opening her.
        //
        // Downgraded rather than refused: the run really did finish, and
        // leaving it stuck in 'running' to punish a bad outcome would be worse
        // than recording what actually happened.
        let outcome = match outcome {
            QueenAutomationOutcome::NeedsOperator => {
                let waiting: bool = transaction.query_row(
                    "SELECT EXISTS(
                         SELECT 1 FROM decision_requests decision
                         JOIN worker_profiles worker ON worker.id = decision.requesting_worker_id
                         WHERE decision.state = 'pending' AND worker.role = 'queen'
                     )",
                    [],
                    |row| row.get(0),
                )?;
                if waiting {
                    QueenAutomationOutcome::NeedsOperator
                } else {
                    QueenAutomationOutcome::NoAction
                }
            }
            other => other,
        };
        // Ending a turn must not certify work that has no current assessment.
        // Close honestly as incomplete instead of trapping a terminal in a
        // finish/retry loop. This neither resumes work nor asks the operator.
        let active: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM queen_automation WHERE id=1 AND run_id=?1
             AND (state IN ('running','uncertain') OR (state IN ('queued','delivering') AND delivered_at IS NOT NULL)))",
            [run_id], |row| row.get(0),
        )?;
        let outcome = if active
            && outcome != QueenAutomationOutcome::Incomplete
            && (!matches!(
                crate::queen_review::review_coverage(&transaction, run_id)?,
                swarm_domain::QueenReviewCoverage::Covered { .. }
            ) || !matches!(
                crate::queen_recovery::recovery_coverage(
                    &transaction,
                    run_id,
                    observations,
                    observations_complete,
                    now
                )?,
                swarm_domain::QueenReviewCoverage::Covered { .. }
            )) {
            QueenAutomationOutcome::Incomplete
        } else {
            outcome
        };
        // Accepted from `uncertain` as well as `running`, and that is the
        // point rather than a loosening.
        //
        // recover_inflight_queen_automation marks a run uncertain whenever the
        // API restarts, which now happens on every app update. Queen's session
        // survives that — the terminal host is a separate service — so she
        // finishes the review she was actually given and the finish was
        // refused because the state had moved underneath her. The run could
        // then never be closed, and its stale fingerprint re-triggered it.
        //
        // Her report is the evidence the delivery landed. Nothing else Swarm
        // can observe settles the uncertainty as well as the recipient saying
        // what it did with the work, and the run_id is a token she only holds
        // because it was delivered to her.
        // What she was given joins what she had seen (ADR 0320).
        let (looked_at, given): (String, Option<String>) = transaction.query_row(
            "SELECT delivered_fingerprint, pending_fingerprint FROM queen_automation WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let seen = given.map_or_else(|| looked_at.clone(), |given| remembered(&given, &looked_at));
        let changed = transaction.execute(
            "UPDATE queen_automation SET state = 'completed', outcome = ?2, finished_at = ?3,
                 delivered_fingerprint = ?4, pending_fingerprint = NULL, updated_at = ?3
             WHERE id = 1 AND run_id = ?1 AND (state IN ('running', 'uncertain')
                 OR (state IN ('queued','delivering') AND delivered_at IS NOT NULL))",
            params![run_id, outcome.to_string(), now, seen],
        )? == 1;
        if changed {
            crate::queen_run_history::record_finish(
                &transaction,
                requested_outcome,
                finished_on_build,
                now,
            )?;
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
            transaction.commit()?;
            return Ok(QueenAutomationFinish::Closed(outcome));
        }
        // Why it was refused, rather than a flat denial that the run exists.
        //
        // "No matching active Queen automation run" was false on its face: the
        // run existed and was simply in a state the update did not cover.
        // Queen spent three calls and a database read to learn that, and the
        // answer was in the row the whole time.
        let marker: Option<(String, Option<String>)> = transaction
            .query_row(
                "SELECT state, run_id FROM queen_automation WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        transaction.commit()?;
        Ok(match marker {
            Some((state, Some(current))) if current == run_id => {
                QueenAutomationFinish::WrongState { state }
            }
            Some((_, Some(current))) => QueenAutomationFinish::DifferentRun { current },
            Some((_, None)) | None => QueenAutomationFinish::NoRun,
        })
    }

    /// Applies the presence ceiling only while an unattended automation marker is active.
    ///
    /// # Errors
    /// Returns an error when automation, presence, or autonomy policy state is unavailable.
    pub fn queen_automation_permits(
        &self,
        action: QueenActionClass,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        let running: bool = connection.query_row(
            "SELECT state = 'running' OR (state IN ('queued','delivering','uncertain')
                 AND delivered_at IS NOT NULL) FROM queen_automation WHERE id = 1",
            [],
            |row| row.get(0),
        )?;
        if !running {
            return Ok(true);
        }
        let policy = queen_autonomy_policy_from_connection(&connection)?;
        let presence = operator_presence_from_connection(&connection, now)?.mode;
        Ok(policy.permits(presence, action, false))
    }

    /// Recovers interrupted delivery without invalidating a confirmed review on a live session.
    ///
    /// # Errors
    /// Returns an error when the durable marker cannot be recovered.
    pub fn recover_inflight_queen_automation(&self) -> Result<usize, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE queen_automation SET state = 'uncertain', updated_at = unixepoch()
             WHERE state = 'delivering'
                OR (state = 'running' AND NOT EXISTS (
                    SELECT 1 FROM worker_sessions session
                    WHERE session.session_id = queen_automation.delivery_session_id
                      AND session.ended_at IS NULL
                ))",
            [],
        )?;
        if changed > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }
}

/// Ends a queued run Queen has no use for, without it reaching her.
/// `finished_at` is the look the next recheck counts from.
fn close_unneeded_run(
    transaction: &rusqlite::Transaction<'_>,
    run_id: &str,
    finished_at: Option<i64>,
    seen: &str,
    count: i64,
    now: i64,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "UPDATE queen_automation
            SET state = 'completed', outcome = 'no_action', finished_at = ?2,
                delivered_fingerprint = ?3, pending_fingerprint = NULL,
                actionable_count = ?4, updated_at = ?5
          WHERE id = 1 AND run_id = ?1 AND state = 'queued'",
        params![run_id, finished_at, seen, count, now],
    )?;
    insert_control_room_event(transaction, ControlRoomEventKind::WorkersChanged)?;
    Ok(())
}

fn queue_run(
    transaction: &rusqlite::Transaction<'_>,
    fingerprint: &str,
    trigger: QueenAutomationTrigger,
    now: i64,
) -> Result<(), TaskStoreError> {
    let count = actionable_count(transaction, now)?;
    transaction.execute(
        "UPDATE queen_automation SET state = 'queued', run_id = ?1, trigger = ?2,
             pending_fingerprint = ?3, actionable_count = ?4, attempts = 0,
             requested_at = ?5, attempted_at = NULL, delivered_at = NULL,
             finished_at = NULL, outcome = NULL, updated_at = ?5 WHERE id = 1",
        params![
            Uuid::now_v7().to_string(),
            trigger.to_string(),
            fingerprint,
            count,
            now
        ],
    )?;
    insert_control_room_event(transaction, ControlRoomEventKind::WorkersChanged)?;
    Ok(())
}

/// Work Queen has something to do about, as one definition.
///
/// Blocked and review work needs her judgment; unassigned ready work needs
/// routing. So does ready work assigned to a worker that is not running —
/// which nothing counted, so nothing noticed. A wake is queued once, at
/// assignment, and never again; when one came back uncertain the work sat
/// assigned to a sleeping worker indefinitely, invisible to every detector,
/// because they all begin from a live session that does not exist. One the
/// operator put to sleep is the exception: its work waits for them (ADR 0352).
/// What is worth waking Queen for.
///
/// Drafts are in this set. A draft is by definition un-triaged — it is work
/// nobody has decided about yet — and Queen deciding is the whole point of her
/// review. Leaving them out meant a board could fill with them and still read
/// as empty: on 2026-08-23 the Hive sat idle for eight hours holding 22 drafts,
/// the oldest five days old, because the only three actionable records had been
/// reviewed once and nothing had changed since.
///
/// ⚠️ A BLOCKED TASK THAT CANNOT MOVE IS NOT ACTIONABLE, or the count never
/// reaches zero and the unchanged-board recheck wakes her every fifteen minutes
/// for ever. In the week of 2026-10-05 she ran 653 times, every run ending
/// "needs operator", while seven of nine blocked tasks were waiting on a date
/// hold or an open prerequisite. These are the holds reassessment already skips
/// (`blocked_review_candidates`). The date passing, the prerequisite finishing
/// or the decision being answered changes this set, and that wakes her. One
/// difference is deliberate: a prerequisite that was abandoned or removed does
/// not hold the task, because it will never finish, and Queen must re-route it.
/// An operator action not yet done, or an outside or date wait before its time,
/// holds the task too, because each names who must act (ADR 0119).
const ACTIONABLE_TASKS: &str = concat!("task.removed_at IS NULL
             AND (
                 -- A draft or review behind work that can still finish is not
                 -- Queen's until it does, the same hold as blocked work below
                 -- (ADR 0135). An abandoned or removed prerequisite holds
                 -- nothing.
                 -- Nor is a review its worker owes an answer on: Queen handed
                 -- it back, and the stalled-work alarm follows the worker
                 -- (ADR 0241). Nor one whose worker owes her a report on her GO (ADR 0254).
                 (task.state IN ('draft','review')
                     AND NOT ", crate::task_waits::unfinished_prerequisite_holds!("task"), "
                     AND NOT (task.state = 'review' AND ", crate::task_waits::review_owed_by_worker!("task"), "))
                 OR (task.state = 'blocked'
                     AND (task.blocked_until IS NULL OR task.blocked_until <= :now)
                     AND NOT ", crate::task_waits::unfinished_prerequisite_holds!("task"), "
                     AND NOT ", crate::task_waits::pending_decision_holds!("task"), "
                     -- A typed wait names who must act, and it is not Queen
                     -- until it clears (ADR 0119).
                     AND NOT ", crate::task_waits::typed_wait_holds!("task", ":now"), ")
                 -- A wait on Queen is hers whatever else holds the task, as
                 -- its next move says, unless the operator is asked (ADR 0166).
                 OR (task.state = 'blocked'
                     AND ", crate::task_waits::queen_wait_holds!("task"), "
                     AND NOT ", crate::task_waits::pending_decision_holds!("task"), ")
                 OR (task.state = 'active' AND EXISTS (
                     SELECT 1 FROM task_prerequisites p LEFT JOIN tasks upstream ON upstream.id = p.prerequisite_id
                     WHERE p.task_id = task.id AND (upstream.id IS NULL OR upstream.removed_at IS NOT NULL OR upstream.state != 'completed')
                 ))
                 OR (task.state = 'ready' AND task.assigned_worker_id IS NULL
                     AND task.shared_repository IS NULL)
                 -- Shared work is Swarm's to hand over while one of its
                 -- repository's workers is live, and Queen's when none is, or
                 -- when its queue's head has waited past its limit while one
                 -- of them sleeps that she may wake: she decides who wakes
                 -- (ADR 0198, 0244, 0273).
                 OR ", crate::shared_tasks::shared_work_for_queen!("task", ":now"), "
                 -- Awaiting release whose longest stay in its workspace has
                 -- waited past a day, or four hours while whoever releases it
                 -- has nothing Active, names nobody else who will act (ADR
                 -- 0246, ADR 0300).
                 OR ", crate::release_waits::awaiting_release_for_queen!("task", ":now"), "
                 -- A command card that is Queen's to grant waits on nobody else
                 -- (ADR 0158), whatever state its task is in.
                 OR EXISTS (
                     SELECT 1 FROM task_decision_membership membership
                     JOIN decision_requests card ON card.id = membership.decision_id
                     WHERE membership.task_id = task.id AND card.state = 'pending'
                       AND ", crate::queen_grants::queen_card!("card"), ")
                 OR (task.state = 'ready'
                     AND task.assigned_worker_id IS NOT NULL
                     AND NOT EXISTS (
                         SELECT 1 FROM worker_sessions live
                         WHERE live.worker_id = task.assigned_worker_id
                           AND live.ended_at IS NULL
                     )
                     -- Work whose worker the operator put to sleep waits for
                     -- the operator, and nothing here is Queen's (ADR 0352).
                     AND NOT ", crate::worker_sleeps::asleep_by_operator!("task.assigned_worker_id"), ")
             )");

pub(crate) fn actionable_count(
    connection: &rusqlite::Connection,
    now: i64,
) -> Result<i64, rusqlite::Error> {
    let task_count: i64 = connection.query_row(
        &format!("SELECT COUNT(*) FROM tasks task WHERE {ACTIONABLE_TASKS}"),
        rusqlite::named_params! {":now": now},
        |row| row.get(0),
    )?;
    let coordination_attention_count: i64 = connection.query_row(
        &format!(
            "SELECT COUNT(*) {}",
            crate::coordinator::LIVE_ATTENTION_SOURCE
        ),
        [],
        |row| row.get(0),
    )?;
    let message_attention_count: i64 = connection.query_row(
        "SELECT COUNT(*) FROM task_message_deliveries WHERE state IN ('uncertain','rejected')",
        [],
        |row| row.get(0),
    )?;
    Ok(task_count + coordination_attention_count + message_attention_count)
}

/// Attention a run's review need not account for: the three worker-recovery
/// rows, which `queen_recovery::recovery_coverage` checks itself, and a passed
/// decision deadline, which only the operator's answer clears.
const ATTENTION_COVERED_ELSEWHERE: &str = "('stale_owned_work_attention',
    'assigned_ready_work_not_started_attention','owned_work_never_briefed_attention',
    'decision_deadline_passed_attention')";

/// The tasks behind a Queen wake, which her review must then account for
/// (ADR 0241): the actionable tasks, and every task carrying live attention
/// that no other check covers.
///
/// ⚠️ WHAT WOKE HER IS WHAT SHE MUST COVER. Her review was checked only against
/// the tasks whose next move names her, and the wake counted far more: at
/// 00:20Z on 2026-12-11 she was woken for 63 records while 0 tasks named her.
/// Every finish read as covered, "no action" was accepted 508 times on
/// 2026-12-10, and the work she had been woken for was never named back to
/// her.
pub(crate) fn queen_wake_task_ids(
    connection: &rusqlite::Connection,
    now: i64,
) -> Result<std::collections::HashSet<String>, rusqlite::Error> {
    let mut statement = connection.prepare(&format!(
        "SELECT task.id FROM tasks task WHERE {ACTIONABLE_TASKS}
         UNION
         SELECT task.id {attention} AND action.kind NOT IN {ATTENTION_COVERED_ELSEWHERE}",
        attention = crate::coordinator::LIVE_ATTENTION_SOURCE,
    ))?;
    statement
        .query_map(rusqlite::named_params! {":now": now}, |row| row.get(0))?
        .collect()
}

/// The tasks carrying a message exception that woke her (ADR 0241
/// amendment): her own message handed back because its task closed (ADR
/// 0184), or a delivery whose outcome is uncertain.
///
/// ⚠️ COUNTED IN HER WAKE, REQUIRED BY NOTHING. Her wake count and fingerprint
/// have always included these, and her prompt says they are hers to
/// reconcile, but no finish asked for it. On 2026-12-11 five such messages, all
/// on closed tasks, sat for up to four hours while she finished "no action"
/// over them and they went on waking her. A cut list still leaves the run
/// incomplete.
pub(crate) fn queen_wake_message_task_ids(
    connection: &rusqlite::Connection,
) -> Result<Vec<String>, rusqlite::Error> {
    let mut statement = connection.prepare(
        "SELECT DISTINCT message.task_id FROM task_message_deliveries delivery
         JOIN task_messages message ON message.id = delivery.message_id
         WHERE delivery.state IN ('uncertain','rejected')
         ORDER BY message.task_id LIMIT ?1",
    )?;
    statement
        .query_map([MAX_WAKE_MESSAGE_TASKS], |row| row.get(0))?
        .collect()
}

/// More than this many tasks with message exceptions still reads incomplete;
/// only the names are cut.
const MAX_WAKE_MESSAGE_TASKS: i64 = 64;

fn actionable_fingerprint(
    connection: &rusqlite::Connection,
    now: i64,
) -> Result<(String, usize), TaskStoreError> {
    let count = actionable_count(connection, now)?;
    // ⚠️ QUEEN'S OWN ROWS ARE LEFT OUT, OR HER NOTES WAKE HER. A run's baseline
    // is taken when it is claimed, before she writes anything, so a note she
    // adds to a task that stays blocked or in review differed from it on the
    // next tick. On 2026-10-18 that woke her 237 times and she wrote the same
    // review note about 440 times on two RCG Networks tasks. Her state changes
    // still count, through the task's state and the actionable set, and so does
    // anyone else's writing, including writing that lands during her run.
    // ⚠️ AN ENTRY CHANGES WHEN WHY IT IS HERS DOES (ADR 0320). What she has
    // seen stays seen when it leaves her list, so work that comes back as it
    // was does not wake her. A date hold passing and a prerequisite finishing
    // bring work back for a reason, so the hold's date and the count of
    // finished prerequisites are part of the entry.
    let mut statement = connection.prepare(&format!(
        "SELECT task.id, task.state, COALESCE(MAX(activity.sequence), 0), task.blocked_until,
                (SELECT COUNT(*) FROM task_prerequisites gate
                 LEFT JOIN tasks upstream ON upstream.id = gate.prerequisite_id
                 WHERE gate.task_id = task.id
                   AND (upstream.id IS NULL OR upstream.removed_at IS NOT NULL
                        OR upstream.state IN ('completed','abandoned')))
         FROM tasks task LEFT JOIN task_activity activity ON activity.task_id = task.id
             AND NOT EXISTS (SELECT 1 FROM worker_profiles queen
                 WHERE queen.id = activity.actor_id AND queen.role = 'queen')
         WHERE {ACTIONABLE_TASKS}
         GROUP BY task.id, task.state ORDER BY task.id LIMIT :limit"
    ))?;
    let mut rows = statement
        .query_map(
            rusqlite::named_params! {":now": now, ":limit": MAX_FINGERPRINT_TASKS},
            |row| {
                Ok(format!(
                    "{}:{}:{}:{}:{}",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?
                        .map_or_else(String::new, |until| until.to_string()),
                    row.get::<_, i64>(4)?
                ))
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    // ⚠️ A COMMAND CARD IS NEW WHEN IT IS FILED (ADR 0158, 0328). Filing one
    // writes nothing on its task, so one on a task she had seen changed no
    // entry and did not wake her. In the day to 2026-12-19, 85 of the 236 she
    // granted were on a task an earlier card had shown her as it still stood.
    // One entry a card, however many tasks it is linked to.
    let mut cards = connection.prepare(concat!(
        "SELECT card.id FROM decision_requests card
         WHERE card.state = 'pending' AND ",
        crate::queen_grants::queen_card!("card"),
        " AND EXISTS (SELECT 1 FROM task_decision_membership membership
             JOIN tasks task ON task.id = membership.task_id AND task.removed_at IS NULL
             WHERE membership.decision_id = card.id)
         ORDER BY card.id LIMIT ?1"
    ))?;
    rows.extend(
        cards
            .query_map([MAX_FINGERPRINT_TASKS], |row| {
                Ok(format!("card:{}", row.get::<_, String>(0)?))
            })?
            .collect::<Result<Vec<_>, _>>()?,
    );
    let mut attention_statement = connection.prepare(&format!(
        "SELECT action.kind, action.id, task.id, action.evidence_revision
         {source}
         ORDER BY action.id LIMIT ?1",
        source = crate::coordinator::LIVE_ATTENTION_SOURCE,
    ))?;
    rows.extend(
        attention_statement
            .query_map([MAX_FINGERPRINT_TASKS], |row| {
                Ok(format!(
                    "attention:{}:{}:{}:{}",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?,
    );
    let mut messages = connection.prepare(
        // A message handed back because its task closed has no claim (ADR 0184).
        "SELECT message_id, COALESCE(claim_id, ''), state, superseded FROM task_message_deliveries
         WHERE state IN ('uncertain','rejected') ORDER BY updated_at, message_id LIMIT ?1",
    )?;
    rows.extend(
        messages
            .query_map([MAX_FINGERPRINT_MESSAGE_DELIVERIES], |row| {
                Ok(format!(
                    "message:{}:{}:{}:{}",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, bool>(3)?
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?,
    );
    Ok((
        format!("{}|{}", count, rows.join("|")),
        usize::try_from(count).unwrap_or_default(),
    ))
}

/// Whether `board` holds something she has not seen (ADR 0312, 0320): an
/// entry she has not looked at, or, on a board too large to list whole, more
/// work than she saw.
///
/// Both are fingerprints: the count, then one entry per thing. Work leaving
/// the list is not work for her, and any difference woke her: on 2026-12-17 a
/// run came only from what her own last run had settled leaving it, and she
/// closed it in four seconds.
fn holds_something_new(board: &str, looked_at: &str) -> bool {
    more_than_listed(board, looked_at) || !unseen(board, looked_at).is_empty()
}

/// Whether a board too large to list whole holds more work than she saw.
///
/// Within the caps every piece of work has its entry, and the count says
/// nothing more: a count above what she last saw is work coming back. A card
/// is not counted apart from its task.
fn more_than_listed(board: &str, looked_at: &str) -> bool {
    let (count, entries) = fingerprint_parts(board);
    let counted = entries.filter(|entry| !entry.starts_with("card:")).count();
    let listed_whole = usize::try_from(count).is_ok_and(|count| count <= counted);
    !listed_whole && count > fingerprint_parts(looked_at).0
}

/// The entries of `board` she has not looked at, less those she only sees at
/// the recheck.
///
/// ⚠️ AN ALARM THAT WORK STILL WAITS IS NOT NEW WORK WHILE THE WORK IS ON HER
/// LIST (ADR 0328): the task's own entry wakes her. See `STILL_WAITING`.
fn unseen<'a>(board: &'a str, looked_at: &str) -> Vec<&'a str> {
    let (_, seen) = fingerprint_parts(looked_at);
    let seen: std::collections::HashSet<&str> = seen.collect();
    let (_, entries) = fingerprint_parts(board);
    let entries: Vec<&str> = entries.collect();
    let listed: std::collections::HashSet<&str> = entries
        .iter()
        .filter(|entry| alarm_task(entry).is_none())
        .map(|entry| entry_key(entry))
        .collect();
    entries
        .into_iter()
        .filter(|entry| {
            wakes_her(entry)
                && !seen.contains(entry)
                && !(still_waiting(entry)
                    && alarm_task(entry).is_some_and(|task| listed.contains(task)))
        })
        .collect()
}

/// Alarms that say only that a task is still where she saw it: finished work
/// fifteen minutes in Review, with its evidence or without, and a draft a
/// worker filed. In the day to 22:08Z on 2026-12-19 they had nothing else new
/// beside them in 34 of her runs, and she did nothing in 17 of those. The
/// other alarms say something happened, such as a worker that exited.
const STILL_WAITING: &[&str] = &[
    "attention:reviewed_work_without_evidence_attention:",
    "attention:evidenced_work_not_closed_attention:",
    "attention:worker_filed_draft_attention:",
];

fn still_waiting(entry: &str) -> bool {
    STILL_WAITING.iter().any(|kind| entry.starts_with(kind))
}

/// The task an attention entry is about: `attention:kind:id:task:revision`.
fn alarm_task(entry: &str) -> Option<&str> {
    entry.strip_prefix("attention:")?.split(':').nth(2)
}

/// Adds a task, as it stands on her list now, to what she has seen: she has
/// just been given it other than in a review run (ADR 0328).
///
/// Only while it is in `state` and on her list. Work that something still
/// holds is not on it, so it wakes her when that clears. A card filed later
/// has an entry of its own, and anybody else's writing changes the task's.
///
/// A run she is in finishes on the board it was claimed with, so that board
/// takes the entry too, or finishing would forget it. A queued run has no such
/// board yet: it takes one when it is claimed.
pub(crate) fn mark_given(
    connection: &rusqlite::Connection,
    task: &str,
    state: TaskState,
    now: i64,
) -> Result<(), TaskStoreError> {
    let (board, _) = actionable_fingerprint(connection, now)?;
    let as_it_stands = format!("{task}:{state}:");
    let Some(entry) = fingerprint_parts(&board)
        .1
        .find(|entry| entry.starts_with(&as_it_stands))
    else {
        return Ok(());
    };
    let (looked_at, given): (String, Option<String>) = connection.query_row(
        "SELECT delivered_fingerprint, pending_fingerprint FROM queen_automation WHERE id = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let with_entry = |fingerprint: &str| {
        let (count, _) = fingerprint_parts(fingerprint);
        remembered(&format!("{count}|{entry}"), fingerprint)
    };
    connection.execute(
        "UPDATE queen_automation SET delivered_fingerprint = ?1, pending_fingerprint = ?2
         WHERE id = 1",
        params![with_entry(&looked_at), given.as_deref().map(with_entry)],
    )?;
    Ok(())
}

/// Entries that are hers to see and not to be woken for (ADR 0320): a worker
/// resting half an hour on work it owns. Swarm nudges the worker itself at
/// five minutes. In the runs watched on 2026-12-18 a new one woke her five
/// times out of eleven runs that did nothing, and she acted on none, so the
/// operator chose that she sees them at the unchanged-board recheck. They
/// stay on her list and in what she has seen.
const SEEN_AT_THE_RECHECK: &[&str] = &["attention:stale_owned_work_attention:"];

fn wakes_her(entry: &str) -> bool {
    !SEEN_AT_THE_RECHECK
        .iter()
        .any(|prefix| entry.starts_with(prefix))
}

fn fingerprint_parts(fingerprint: &str) -> (i64, impl Iterator<Item = &str>) {
    let (count, entries) = fingerprint.split_once('|').unwrap_or((fingerprint, ""));
    (
        count.parse().unwrap_or(0),
        entries.split('|').filter(|entry| !entry.is_empty()),
    )
}

/// What she has seen once she looks at `board` (ADR 0320): its count, its
/// entries, then each entry of `looked_at` that is not on it, in the version
/// she saw last.
///
/// ⚠️ WHAT LEAVES HER LIST STAYS SEEN. ADR 0312 forgot it, so work that came
/// back unchanged woke her: on 2026-12-18 one Awaiting release task left her
/// list and came back four times in an hour, each time for a run she closed
/// with nothing done.
fn remembered(board: &str, looked_at: &str) -> String {
    let (count, entries) = fingerprint_parts(board);
    let (_, seen) = fingerprint_parts(looked_at);
    let mut keys = std::collections::HashSet::new();
    let kept: Vec<&str> = entries
        .chain(seen)
        .filter(|entry| keys.insert(entry_key(entry)))
        .take(MAX_REMEMBERED_ENTRIES)
        .collect();
    format!("{count}|{}", kept.join("|"))
}

/// What an entry is about, without its version: a task's id, an attention
/// record's kind and id, a message delivery's id, a command card's id.
fn entry_key(entry: &str) -> &str {
    let fields = if entry.starts_with("attention:") {
        3
    } else if entry.starts_with("message:") || entry.starts_with("card:") {
        2
    } else {
        1
    };
    entry
        .match_indices(':')
        .nth(fields - 1)
        .map_or(entry, |(at, _)| &entry[..at])
}

/// Resumes a review whose delivery was written to a Queen terminal that has
/// since ended.
///
/// Ending the exact delivery session proves that process can no longer finish
/// its turn; it does NOT prove the earlier message went unread. Keep the same
/// run identity and receipts so the restored conversation can reconcile prior
/// work. Both confirmed Running and Uncertain reviews need this lifecycle
/// recovery, including an engine replacement while the API remains alive.
/// Live sessions and completed reviews are never requeued by this path.
///
/// This is deliberately keyed on session identity rather than on comparing an
/// attempt time to a session start. Identity is exact, and the lifecycle
/// already validates the exact session elsewhere for the same reason.
fn resume_run_delivered_to_an_ended_queen_session(
    transaction: &rusqlite::Transaction<'_>,
    now: i64,
) -> Result<(), TaskStoreError> {
    let changed = transaction.execute(
        "UPDATE queen_automation
         SET state = 'queued', attempts = 0, attempted_at = NULL,
             delivery_session_id = NULL, delivered_at = NULL, finished_at = NULL,
             outcome = NULL, updated_at = ?1
         WHERE id = 1 AND state IN ('uncertain', 'running') AND run_id IS NOT NULL
           AND delivery_session_id IS NOT NULL
           AND NOT EXISTS (
               SELECT 1 FROM worker_sessions session
               WHERE session.session_id = queen_automation.delivery_session_id
                 AND session.ended_at IS NULL
           )",
        [now],
    )?;
    if changed > 0 {
        insert_control_room_event(transaction, ControlRoomEventKind::WorkersChanged)?;
    }
    Ok(())
}

/// Gives up on an uncertain run nothing could settle, so automation resumes.
///
/// Uncertain is the state Swarm enters when it cannot confirm a review reached
/// Queen, and both exits from it are exact: the delivery session ended, or the
/// run marker is still on Queen's screen. Neither is guaranteed to arrive. The
/// API going down mid-run marks every run uncertain, an app reload does not end
/// Queen's terminal — the terminal host is a separate service — and the marker
/// scrolls out of the visible window within minutes of a busy session. That
/// combination is ordinary, not exotic.
///
/// What it cost: `observe_queen_automation` will not queue while a run is
/// uncertain, so one unsettleable run stopped every automatic review from then
/// on. The board kept filling and Queen was never asked to look at it again.
/// The control room showed a state, nothing raised an alarm, and the only exit
/// was an operator pressing the button — which is precisely the dependency the
/// automation exists to remove, and precisely what is absent overnight.
///
/// Abandoning rather than replaying is what makes this safe. The uncertain
/// state exists to stop a review being DOUBLED, and that risk lives in reusing
/// the run id: Queen holding the original could finish a run somebody else had
/// already re-delivered. Here the run is dropped instead, and the next
/// observation queues a new one with a new id and a fresh prompt. A Queen still
/// working the old run can still close it — `finish_queen_automation_run`
/// accepts `uncertain` — and at worst reads one duplicated review request,
/// which costs a turn. Sitting still until morning costs the night.
///
/// Age is measured from the run's own timestamps, not from `updated_at`.
/// `updated_at` is written with the database's clock while everything that
/// decides here takes an injected `now`, so a comparison against it is between
/// two different clocks and, in a test, never true.
fn abandon_unsettled_uncertain_run(
    transaction: &rusqlite::Transaction<'_>,
    now: i64,
) -> Result<(), TaskStoreError> {
    let changed = transaction.execute(
        "UPDATE queen_automation
         SET state = 'idle', run_id = NULL, trigger = NULL, pending_fingerprint = NULL,
             delivery_session_id = NULL, attempts = 0, attempted_at = NULL,
             delivered_at = NULL, finished_at = NULL, outcome = NULL, updated_at = ?1
         WHERE id = 1 AND state = 'uncertain'
           AND COALESCE(delivered_at, requested_at, updated_at) + ?2 <= ?1",
        params![now, ABANDON_UNSETTLED_UNCERTAIN_SECONDS],
    )?;
    if changed > 0 {
        insert_control_room_event(transaction, ControlRoomEventKind::WorkersChanged)?;
    }
    Ok(())
}

fn expire_stale_run(
    transaction: &rusqlite::Transaction<'_>,
    now: i64,
) -> Result<(), TaskStoreError> {
    let changed = transaction.execute(
        "UPDATE queen_automation SET state = 'uncertain', updated_at = ?1
         WHERE state = 'running' AND delivered_at IS NOT NULL AND delivered_at + ?2 <= ?1",
        params![now, RUN_TIMEOUT_SECONDS],
    )?;
    if changed > 0 {
        insert_control_room_event(transaction, ControlRoomEventKind::WorkersChanged)?;
    }
    Ok(())
}

fn queen_owned_count(connection: &rusqlite::Connection) -> Result<usize, TaskStoreError> {
    // Use the board's projection and domain owner derivation rather than a
    // second SQL interpretation of what constitutes a genuine hold.
    let sql = format!(
        "{} WHERE t.removed_at IS NULL AND NOT {}",
        TaskStore::TASK_PROJECTION,
        TaskStore::SETTLED_PREDICATE,
    );
    let mut statement = connection.prepare(&sql)?;
    let tasks = statement.query_map([], crate::task_from_row)?;
    let mut count = 0;
    for task in tasks {
        let task = task?;
        if !matches!(
            task.state,
            swarm_domain::TaskState::Completed | swarm_domain::TaskState::Abandoned
        ) && task.next_move_owner == swarm_domain::NextMoveOwner::Queen
        {
            count += 1;
        }
    }
    Ok(count)
}

fn waiting_reason(
    connection: &rusqlite::Connection,
    state: QueenAutomationState,
    now: i64,
) -> Result<Option<String>, TaskStoreError> {
    if state != QueenAutomationState::Queued {
        return Ok(None);
    }
    let engaged: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_profiles queen JOIN worker_engagements engagement ON engagement.worker_id = queen.id WHERE queen.role = 'queen' AND engagement.expires_at > ?1)",
        [now], |row| row.get(0),
    )?;
    if engaged {
        return Ok(Some("Waiting while you are working with Queen".into()));
    }
    let takeover: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_federation_steward_takeover_leases WHERE state = 'active' AND expires_at > ?1)",
        [now], |row| row.get(0),
    )?;
    if takeover {
        return Ok(Some("Paused during Steward takeover".into()));
    }
    let session: Option<String> = connection
        .query_row(
            "SELECT session.session_id FROM worker_profiles queen
         JOIN worker_sessions session ON session.worker_id = queen.id
         WHERE queen.role = 'queen' AND session.ended_at IS NULL
         ORDER BY session.started_at DESC, session.session_id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let Some(session) = session else {
        return Ok(Some("Waiting for Queen to wake".into()));
    };
    let session = WorkerSessionId::from_str(&session).map_err(|_| rusqlite::Error::InvalidQuery)?;
    // Match the current run AND live session. An old prompt observation must
    // not explain a replacement session or a subsequent review request.
    let hold: Option<String> = connection
        .query_row(
            "SELECT refusal.kind FROM coordinator_refusals refusal
         JOIN queen_automation run ON refusal.subject = 'queen-run:' || run.run_id
         JOIN worker_sessions session ON session.session_id = refusal.session_id
         WHERE run.id = 1 AND refusal.session_id = ?1
           AND refusal.worker_id = session.worker_id AND session.ended_at IS NULL
           AND refusal.cleared_at IS NULL
           AND refusal.kind IN ('delivery_held_open_prompt', 'delivery_held_unsent_text')
         ORDER BY refusal.last_observed_at DESC LIMIT 1",
            [session.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    Ok(hold.map(|kind| if kind == "delivery_held_unsent_text" {
        "Last delivery check found unsent text at Queen's prompt; automatic delivery will not alter it".into()
    } else {
        "Last delivery check found Queen waiting for input; automatic delivery is held".into()
    }))
}

pub(super) fn parse_outcome(value: &str) -> Result<QueenAutomationOutcome, rusqlite::Error> {
    match value {
        "completed" => Ok(QueenAutomationOutcome::Completed),
        "needs_operator" => Ok(QueenAutomationOutcome::NeedsOperator),
        "no_action" => Ok(QueenAutomationOutcome::NoAction),
        "incomplete" => Ok(QueenAutomationOutcome::Incomplete),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

pub(super) fn migrate_queen_conductor(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS queen_automation (
             id INTEGER PRIMARY KEY CHECK (id = 1),
             enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0,1)),
             state TEXT NOT NULL DEFAULT 'idle' CHECK (state IN ('idle','queued','delivering','running','completed','uncertain')),
             run_id TEXT,
             trigger TEXT CHECK (trigger IS NULL OR trigger IN ('actionable_work','manual')),
             delivered_fingerprint TEXT NOT NULL DEFAULT '',
             pending_fingerprint TEXT,
             actionable_count INTEGER NOT NULL DEFAULT 0,
             attempts INTEGER NOT NULL DEFAULT 0,
             requested_at INTEGER,
             attempted_at INTEGER,
             delivered_at INTEGER,
             finished_at INTEGER,
             outcome TEXT CHECK (outcome IS NULL OR outcome IN ('completed','needs_operator','no_action')),
             updated_at INTEGER NOT NULL DEFAULT (unixepoch())
         );
         INSERT OR IGNORE INTO queen_automation (id) VALUES (1);
         PRAGMA user_version = 61;"
    )
}

/// Records which terminal each review was written to.
///
/// A separate forward step rather than an edit to the migration that created
/// the table. Every installed database has already passed that version, so a
/// column added there reaches new databases only — which is how this column
/// came to be queried in production before it existed.
pub(super) fn migrate_queen_delivery_session(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    let has_delivery_session: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('queen_automation') WHERE name = 'delivery_session_id')",
        [],
        |row| row.get(0),
    )?;
    if !has_delivery_session {
        transaction
            .execute_batch("ALTER TABLE queen_automation ADD COLUMN delivery_session_id TEXT;")?;
    }
    transaction.pragma_update(None, "user_version", QUEEN_DELIVERY_SESSION_SCHEMA_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queen_review::tests::{hold, start_review};
    use swarm_domain::{ProviderKind, TaskActivityActor, TaskPriority};

    fn idle_review_observation() -> swarm_domain::QueenReviewContinuationObservation {
        swarm_domain::QueenReviewContinuationObservation {
            current_complete_snapshot: true,
            activity: swarm_domain::RecoveryTerminalActivity::Resting,
            background_work: false,
            operator_engaged: false,
            unsent_input: Some(false),
        }
    }

    /// Only a review waiting to be delivered reads as queued: not one being
    /// delivered, nor one that disabling automation dropped.
    #[test]
    fn a_review_reads_as_queued_only_until_it_is_claimed() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        assert!(!store.queen_review_queued().unwrap(), "nothing requested");
        store.set_queen_automation_enabled(true, 99).unwrap();
        store.request_queen_automation_run(100).unwrap();
        assert!(store.queen_review_queued().unwrap());
        let run = store.claim_queen_automation(101).unwrap().unwrap();
        assert!(!store.queen_review_queued().unwrap(), "being delivered");
        store
            .complete_queen_automation_delivery(&run.run_id, 102)
            .unwrap();
        store
            .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::Completed, 103)
            .unwrap();
        store.request_queen_automation_run(104).unwrap();
        assert!(store.queen_review_queued().unwrap());
        store.set_queen_automation_enabled(false, 105).unwrap();
        assert!(
            !store.queen_review_queued().unwrap(),
            "disabling drops a review nobody was handed"
        );
    }

    #[test]
    fn idle_review_continuation_is_same_run_bounded_and_finish_wins() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.set_queen_automation_enabled(true, 99).unwrap();
        store.request_queen_automation_run(100).unwrap();
        let first = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&first.run_id, 102)
            .unwrap();
        assert!(
            !store
                .continue_idle_queen_review("wrong-run", session, idle_review_observation(), 103)
                .unwrap()
        );
        assert!(
            !store
                .continue_idle_queen_review(
                    &first.run_id,
                    WorkerSessionId::new(),
                    idle_review_observation(),
                    103
                )
                .unwrap()
        );
        store
            .renew_worker_engagement(session, None, 103, 10)
            .unwrap();
        assert!(
            !store
                .continue_idle_queen_review(&first.run_id, session, idle_review_observation(), 104)
                .unwrap()
        );
        for now in [114, 118] {
            assert!(
                store
                    .continue_idle_queen_review(
                        &first.run_id,
                        session,
                        idle_review_observation(),
                        now
                    )
                    .unwrap()
            );
            assert!(
                !store
                    .continue_idle_queen_review(
                        &first.run_id,
                        session,
                        idle_review_observation(),
                        now
                    )
                    .unwrap()
            );
            let continuation = store.claim_queen_automation(now + 1).unwrap().unwrap();
            assert_eq!(continuation.run_id, first.run_id);
            assert_eq!(continuation.session_id, session);
            store
                .complete_queen_automation_delivery(&continuation.run_id, now + 2)
                .unwrap();
        }
        assert!(
            !store
                .continue_idle_queen_review(&first.run_id, session, idle_review_observation(), 121)
                .unwrap()
        );
        assert_eq!(store.queen_automation_status(121).unwrap().attempts, 3);
        assert!(
            store
                .idle_queen_review_budget_exhausted(
                    &first.run_id,
                    session,
                    idle_review_observation(),
                    121
                )
                .unwrap()
        );
        let mut working = idle_review_observation();
        working.activity = swarm_domain::RecoveryTerminalActivity::Working;
        assert!(
            !store
                .idle_queen_review_budget_exhausted(&first.run_id, session, working, 121)
                .unwrap()
        );
        store
            .finish_queen_automation_run(&first.run_id, QueenAutomationOutcome::Incomplete, 122)
            .unwrap();
        assert!(
            !store
                .continue_idle_queen_review(&first.run_id, session, idle_review_observation(), 123)
                .unwrap()
        );
    }

    #[test]
    fn queued_continuation_accepts_concurrent_finish_without_new_delivery() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.set_queen_automation_enabled(true, 99).unwrap();
        store.request_queen_automation_run(100).unwrap();
        let run = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, 102)
            .unwrap();
        assert!(
            store
                .continue_idle_queen_review(&run.run_id, session, idle_review_observation(), 103)
                .unwrap()
        );
        assert_eq!(
            store.unfinished_queen_review().unwrap(),
            Some((run.run_id.clone(), session))
        );
        assert!(
            !store
                .queen_automation_permits(QueenActionClass::ExternalSideEffect, 103)
                .unwrap()
        );
        assert_eq!(
            store
                .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::Incomplete, 104)
                .unwrap(),
            QueenAutomationFinish::Closed(QueenAutomationOutcome::Incomplete)
        );
        assert!(store.claim_queen_automation(105).unwrap().is_none());
    }

    #[test]
    fn disabling_automation_holds_continuation_without_erasing_delivered_run() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.set_queen_automation_enabled(true, 99).unwrap();
        store.request_queen_automation_run(100).unwrap();
        let run = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, 102)
            .unwrap();
        assert!(
            store
                .continue_idle_queen_review(&run.run_id, session, idle_review_observation(), 103)
                .unwrap()
        );
        let paused = store.set_queen_automation_enabled(false, 104).unwrap();
        assert_eq!(paused.run_id.as_deref(), Some(run.run_id.as_str()));
        assert!(store.claim_queen_automation(105).unwrap().is_none());
        assert_eq!(
            store
                .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::Incomplete, 106)
                .unwrap(),
            QueenAutomationFinish::Closed(QueenAutomationOutcome::Incomplete)
        );
    }

    #[test]
    fn unfinished_review_read_preserves_identity_without_lifecycle_side_effects() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        assert_eq!(store.unfinished_queen_review().unwrap(), None);
        store.request_queen_automation_run(100).unwrap();
        assert_eq!(store.unfinished_queen_review().unwrap(), None);
        let delivery = store.claim_queen_automation(101).unwrap().unwrap();
        assert_eq!(store.unfinished_queen_review().unwrap(), None);
        store
            .complete_queen_automation_delivery(&delivery.run_id, 102)
            .unwrap();
        let expected = Some((delivery.run_id.clone(), session));
        for _ in 0..3 {
            assert_eq!(store.unfinished_queen_review().unwrap(), expected);
        }
        // An API restart changes delivery certainty, not the review identity.
        store.recover_inflight_queen_automation().unwrap();
        assert_eq!(store.unfinished_queen_review().unwrap(), expected);
        store
            .finish_queen_automation_run(&delivery.run_id, QueenAutomationOutcome::NoAction, 103)
            .unwrap();
        assert_eq!(store.unfinished_queen_review().unwrap(), None);
    }

    #[test]
    fn run_now_reuses_queued_delivering_and_running_review_without_replay() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        let original = store.request_queen_automation_run(100).unwrap();
        store
            .renew_worker_engagement(session, None, 100, 10)
            .unwrap();
        let held = store.request_queen_automation_run(101).unwrap();
        assert_eq!(held.run_id, original.run_id);
        assert_eq!(held.requested_at, original.requested_at);
        assert_eq!(held.attempts, 0);
        assert!(held.waiting_reason.is_some());
        assert!(store.claim_queen_automation(101).unwrap().is_none());
        let delivery = store.claim_queen_automation(111).unwrap().unwrap();
        let delivering = store.request_queen_automation_run(112).unwrap();
        assert_eq!(delivering.run_id, original.run_id);
        assert_eq!(delivering.state, QueenAutomationState::Delivering);
        assert_eq!(delivering.attempts, 1);
        assert!(store.claim_queen_automation(112).unwrap().is_none());
        store
            .complete_queen_automation_delivery(&delivery.run_id, 113)
            .unwrap();
        let running = store.request_queen_automation_run(114).unwrap();
        assert_eq!(running.run_id, original.run_id);
        assert_eq!(running.state, QueenAutomationState::Running);
        assert_eq!(running.delivered_at, Some(113));
        assert_eq!(running.attempts, 1);
        assert!(store.claim_queen_automation(114).unwrap().is_none());
    }

    #[test]
    fn finished_run_does_not_erase_live_queen_ownership() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let task = store
            .create_task("Untriaged draft", "/workspace/test")
            .unwrap();
        store.request_queen_automation_run(100).unwrap();
        let delivery = store.claim_queen_automation(100).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&delivery.run_id, 101)
            .unwrap();
        store
            .finish_queen_automation_run(&delivery.run_id, QueenAutomationOutcome::NoAction, 102)
            .unwrap();
        let status = store.queen_automation_status(103).unwrap();
        assert_eq!(status.state, QueenAutomationState::Completed);
        assert_eq!(status.queen_owned_count, Some(1));
        store
            .transition_task(task.id, TaskState::Abandoned)
            .unwrap();
        assert_eq!(
            store
                .queen_automation_status(104)
                .unwrap()
                .queen_owned_count,
            Some(0)
        );
    }

    #[test]
    fn review_priority_requires_delivery_during_this_queued_run_and_live_session() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.record_coordination_delivery(session, 99).unwrap();
        store.request_queen_automation_run(100).unwrap();
        assert!(!store.queen_review_has_yielded_to_delivery().unwrap());
        store.record_coordination_delivery(session, 100).unwrap();
        assert!(store.queen_review_has_yielded_to_delivery().unwrap());
        // API recovery does not erase ordering evidence for a queued run.
        store.recover_inflight_queen_automation().unwrap();
        assert!(store.queen_review_has_yielded_to_delivery().unwrap());
        let delivery = store.claim_queen_automation(401).unwrap().unwrap();
        assert!(!store.queen_review_has_yielded_to_delivery().unwrap());
        store
            .defer_queen_automation_delivery(&delivery.run_id, 402)
            .unwrap();
        assert!(store.queen_review_has_yielded_to_delivery().unwrap());
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = 403 WHERE session_id = ?1",
                [session.to_string()],
            )
            .unwrap();
        assert!(!store.queen_review_has_yielded_to_delivery().unwrap());
    }

    #[test]
    /// ADR 0202: a delivery to Queen does not hold her next review back. The
    /// review waited up to 84 minutes behind deliveries that each restarted
    /// her five-minute gap; now only her own resting prompt paces her.
    fn queued_queen_review_is_not_paced_by_a_recent_delivery() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.request_queen_automation_run(100).unwrap();
        store.record_coordination_delivery(session, 100).unwrap();
        assert_eq!(
            store.queen_automation_status(100).unwrap().waiting_reason,
            None,
            "nothing to wait for the moment after a delivery"
        );
        assert!(!store.coordination_is_cooling_down(session, 100).unwrap());
        assert_eq!(
            store.next_coordination_cooldown_end(100).unwrap(),
            None,
            "Queen's terminal gives the supervisor nothing to wake for"
        );
        assert!(
            store.queen_review_has_yielded_to_delivery().unwrap(),
            "the ordering after a yield is unchanged"
        );
        store
            .renew_worker_engagement(session, None, 101, 60)
            .unwrap();
        assert_eq!(
            store
                .queen_automation_status(102)
                .unwrap()
                .waiting_reason
                .as_deref(),
            Some("Waiting while you are working with Queen")
        );
    }

    #[test]
    fn queued_queen_review_names_only_its_current_session_prompt_hold() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        let run = store.request_queen_automation_run(100).unwrap();
        let subject = format!("queen-run:{}", run.run_id.unwrap());
        let kind = crate::REFUSAL_DELIVERY_HELD_UNSENT_TEXT;
        store
            .record_coordinator_refusal(
                kind,
                "queen-run:old",
                Some(queen.id),
                Some(session),
                "private text must not be exposed",
                100,
            )
            .unwrap();
        assert_eq!(
            store.queen_automation_status(101).unwrap().waiting_reason,
            None
        );
        store
            .record_coordinator_refusal(
                kind,
                &subject,
                Some(queen.id),
                Some(session),
                "private text must not be exposed",
                101,
            )
            .unwrap();
        assert_eq!(
            store
                .queen_automation_status(102)
                .unwrap()
                .waiting_reason
                .as_deref(),
            Some(
                "Last delivery check found unsent text at Queen's prompt; automatic delivery will not alter it"
            )
        );
        store
            .clear_coordinator_refusal(kind, &subject, 103)
            .unwrap();
        assert_eq!(
            store.queen_automation_status(104).unwrap().waiting_reason,
            None
        );
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD,
                &subject,
                Some(queen.id),
                Some(session),
                "not included in output",
                105,
            )
            .unwrap();
        assert_eq!(
            store
                .queen_automation_status(106)
                .unwrap()
                .waiting_reason
                .as_deref(),
            Some("Last delivery check found Queen waiting for input; automatic delivery is held")
        );
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = 107 WHERE session_id = ?1",
                [session.to_string()],
            )
            .unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        assert_eq!(
            store.queen_automation_status(108).unwrap().waiting_reason,
            None
        );
    }

    /// A message handed back to Queen because its task closed wakes her, and
    /// its missing claim does not break the reading that decides to (ADR 0184).
    #[test]
    fn a_message_handed_back_on_a_closed_task_wakes_queen() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let task = store.create_task("Released work", "/workspace").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.set_queen_automation_enabled(true, 100).unwrap();
        let message = store
            .send_task_message(
                task.id,
                crate::MessageEnd::queen(),
                crate::MessageEnd::worker(worker.id),
                "Report here once it is released.",
                100,
            )
            .unwrap();
        store.transition_task(task.id, TaskState::Review).unwrap();
        store
            .transition_task(task.id, TaskState::Completed)
            .unwrap();
        let before = store.queen_automation_status(100).unwrap().actionable_count;

        assert!(store.claim_task_messages(101).unwrap().is_empty());
        assert_eq!(
            store.queen_automation_status(101).unwrap().actionable_count,
            before + 1
        );
        assert!(store.observe_queen_automation(101).unwrap());

        store
            .reconcile_task_message(&message.id, None, false, "Sent on the open task", 102)
            .unwrap();
        assert_eq!(
            store.queen_automation_status(102).unwrap().actionable_count,
            before
        );
    }

    #[test]
    fn delivery_exception_alone_requests_queen_review_and_resolution_goes_quiet() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let task = store.create_task("Ongoing work", "/workspace").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.set_queen_automation_enabled(true, 100).unwrap();
        assert_eq!(
            store.queen_automation_status(100).unwrap().actionable_count,
            0
        );
        let message = store
            .send_task_message(
                task.id,
                crate::MessageEnd::queen(),
                crate::MessageEnd::worker(worker.id),
                "Which SHA?",
                100,
            )
            .unwrap();
        let claim = store.claim_task_messages(100).unwrap().remove(0);
        store
            .finish_task_message(&claim, crate::TaskMessageResult::Uncertain, 100)
            .unwrap();
        assert_eq!(
            store.queen_automation_status(100).unwrap().actionable_count,
            1
        );
        assert!(store.observe_queen_automation(100).unwrap());
        assert!(
            !store.observe_queen_automation(100).unwrap(),
            "one run, not a run per observation"
        );
        let delivery = store.claim_queen_automation(100).unwrap().unwrap();
        assert_eq!(delivery.actionable_count, 1);
        store
            .complete_queen_automation_delivery(&delivery.run_id, 100)
            .unwrap();
        store
            .reconcile_task_message(
                &message.id,
                Some(&claim.claim_id),
                false,
                "Read and handled",
                100,
            )
            .unwrap();
        store
            .finish_queen_automation_run(&delivery.run_id, QueenAutomationOutcome::Completed, 100)
            .unwrap();
        assert_eq!(
            store.queen_automation_status(100).unwrap().actionable_count,
            0
        );
        assert!(!store.observe_queen_automation(100).unwrap());
        assert!(
            !store
                .observe_queen_automation(100 + RECHECK_UNCHANGED_BOARD_SECONDS)
                .unwrap()
        );
    }

    #[test]
    fn delivery_fingerprint_tracks_claim_identity_not_time_or_message_body() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let task = store.create_task("Work", "/workspace").unwrap();
        let message = store
            .send_task_message(
                task.id,
                crate::MessageEnd::queen(),
                crate::MessageEnd::worker(worker.id),
                "private message content",
                100,
            )
            .unwrap();
        let claim = store.claim_task_messages(100).unwrap().remove(0);
        store
            .finish_task_message(&claim, crate::TaskMessageResult::Rejected, 100)
            .unwrap();
        let first = actionable_fingerprint(&store.connection().unwrap(), 0).unwrap();
        assert!(!first.0.contains("private message content"));
        store
            .reconcile_task_message(
                &message.id,
                Some(&claim.claim_id),
                true,
                "Retry explicitly",
                100,
            )
            .unwrap();
        let retry = store.claim_task_messages(100).unwrap().remove(0);
        store
            .finish_task_message(&retry, crate::TaskMessageResult::Rejected, 100)
            .unwrap();
        let next = actionable_fingerprint(&store.connection().unwrap(), 0).unwrap();
        assert_eq!(first.1, next.1);
        assert_ne!(
            first.0, next.0,
            "same time and count, different failed attempt"
        );
    }

    #[test]
    fn prerequisite_completion_changes_review_fingerprint_without_rewriting_blocked_work() {
        let store = TaskStore::in_memory().unwrap();
        let a = store.create_task("Consumer", "/consumer").unwrap();
        let b = store.create_task("Contract", "/contract").unwrap();
        store.transition_task(a.id, TaskState::Ready).unwrap();
        store.transition_task(a.id, TaskState::Blocked).unwrap();
        store.transition_task(b.id, TaskState::Ready).unwrap();
        store.transition_task(b.id, TaskState::Active).unwrap();
        store
            .add_task_prerequisite(
                a.id,
                b.id,
                "Private contract reason",
                &swarm_domain::TaskActivityActor::operator(),
                10,
            )
            .unwrap();
        let before = actionable_fingerprint(&store.connection().unwrap(), 0).unwrap();
        assert_eq!(
            before,
            actionable_fingerprint(&store.connection().unwrap(), 0).unwrap()
        );
        assert!(!before.0.contains("Private contract reason"));
        store.transition_task(b.id, TaskState::Review).unwrap();
        store.transition_task(b.id, TaskState::Completed).unwrap();
        let after = actionable_fingerprint(&store.connection().unwrap(), 0).unwrap();
        // Waiting on an open prerequisite, the consumer cannot move and is not
        // counted. Its prerequisite finishing is what makes it actionable.
        assert_eq!((before.1, after.1), (0, 1));
        assert_ne!(before.0, after.0);
        assert_eq!(store.get_task(a.id).unwrap().updated_at, 10);
        assert_eq!(store.get_task(a.id).unwrap().state, TaskState::Blocked);
    }

    #[test]
    fn held_review_retries_are_quiet_but_delivery_and_recovery_publish() {
        for recover in [false, true] {
            let store = TaskStore::in_memory().unwrap();
            let queen = store.ensure_queen("/workspace/queen").unwrap();
            store
                .bind_worker_session(queen.id, WorkerSessionId::new())
                .unwrap();
            store.request_queen_automation_run(100).unwrap();
            let cursor = store.list_control_room_events(0).unwrap().next_cursor;
            for now in 101..111 {
                let delivery = store.claim_queen_automation(now).unwrap().unwrap();
                assert!(
                    store
                        .defer_queen_automation_delivery(&delivery.run_id, now)
                        .unwrap()
                );
            }
            let delivery = store.claim_queen_automation(111).unwrap().unwrap();
            assert!(
                store
                    .list_control_room_events(cursor)
                    .unwrap()
                    .events
                    .is_empty()
            );
            if recover {
                assert_eq!(store.recover_inflight_queen_automation().unwrap(), 1);
                assert_eq!(store.recover_inflight_queen_automation().unwrap(), 0);
            } else {
                assert!(
                    store
                        .complete_queen_automation_delivery(&delivery.run_id, 112)
                        .unwrap()
                );
            }
            let page = store.list_control_room_events(cursor).unwrap();
            assert_eq!(page.events.len(), 1);
            assert_eq!(page.events[0].kind, ControlRoomEventKind::WorkersChanged);
        }
    }

    #[test]
    fn review_hold_tracks_its_run_not_the_queens_general_activity() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.request_queen_automation_run(100).unwrap();
        let first = store.claim_queen_automation(101).unwrap().unwrap();
        let subject = format!("queen-run:{}", first.run_id);
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD,
                "queen-review",
                Some(queen.id),
                Some(session),
                "legacy",
                102,
            )
            .unwrap();
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD,
                &subject,
                Some(queen.id),
                Some(session),
                "first run",
                102,
            )
            .unwrap();
        store
            .defer_queen_automation_delivery(&first.run_id, 103)
            .unwrap();
        assert_eq!(
            store.standing_coordinator_refusals(1_000, 0).unwrap().len(),
            1
        );
        store.claim_queen_automation(104).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&first.run_id, 105)
            .unwrap();
        assert!(
            store
                .standing_coordinator_refusals(1_000, 0)
                .unwrap()
                .is_empty()
        );
        store
            .finish_queen_automation_run(&first.run_id, QueenAutomationOutcome::Completed, 106)
            .unwrap();
        store.request_queen_automation_run(107).unwrap();
        let next = store.claim_queen_automation(108).unwrap().unwrap();
        let next_subject = format!("queen-run:{}", next.run_id);
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD_UNSENT_TEXT,
                &next_subject,
                Some(queen.id),
                Some(session),
                "next run",
                109,
            )
            .unwrap();
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD,
                &subject,
                Some(queen.id),
                Some(session),
                "late old",
                110,
            )
            .unwrap();
        store
            .clear_coordinator_refusal(crate::REFUSAL_DELIVERY_HELD, &subject, 111)
            .unwrap();
        let holds = store.standing_coordinator_refusals(1_000, 0).unwrap();
        assert_eq!(holds.len(), 1);
        assert_eq!(holds[0].subject, next_subject);
    }

    /// "She has been idle for the last 30 minutes when we have workers with
    /// work they could start on and reviews that need to be done."
    ///
    /// Measured: Queen ran, returned `no_action`, and was still idle nineteen
    /// minutes later with 22 tasks ready, 3 in review and workers doing
    /// nothing. The board had not changed, so the fingerprint gate never woke
    /// her — and the board only changes when somebody acts on it, which is her.
    #[test]
    fn a_verdict_on_an_unchanged_board_expires() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store
            .create_task_with_details(
                "Waiting on judgement",
                "",
                TaskPriority::Normal,
                "/workspace",
            )
            .unwrap();
        store.set_queen_automation_enabled(true, 100).unwrap();

        // She looks, and decides there is nothing to do.
        let delivery = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&delivery.run_id, 102)
            .unwrap();
        store
            .finish_queen_automation_run(&delivery.run_id, QueenAutomationOutcome::NoAction, 110)
            .unwrap();

        // Nothing about the board changed, so she is not woken straight away.
        assert!(!store.observe_queen_automation(200).unwrap());

        // But the verdict does not stand forever.
        assert!(
            store
                .observe_queen_automation(110 + RECHECK_UNCHANGED_BOARD_SECONDS + 1)
                .unwrap(),
            "an unchanged board is worth another look once the verdict is stale"
        );
    }

    /// On 2026-10-18 Queen ran 237 times, about 22 hours of runs, and wrote
    /// "Queen review (`external_condition`)" about 440 times on two blocked
    /// RCG Networks tasks. Her note moved the task's newest activity, the
    /// finished run kept the fingerprint from before she wrote it, and the next
    /// tick read her own note as a changed board. The unchanged-board recheck
    /// never applied.
    #[test]
    fn her_own_notes_do_not_wake_her_but_anyone_elses_do() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let task = store
            .create_task_with_details(
                "Waiting on Spectrum",
                "",
                TaskPriority::Normal,
                "/workspace",
            )
            .unwrap();
        store.set_queen_automation_enabled(true, 100).unwrap();

        // She reviews it, writes down what it waits on, and finishes.
        let run = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, 102)
            .unwrap();
        store
            .append_task_correction(
                task.id,
                "Queen review (external_condition): waits on Spectrum",
                &TaskActivityActor::worker(queen.id),
            )
            .unwrap();
        store
            .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::NoAction, 110)
            .unwrap();

        assert!(
            !store.observe_queen_automation(111).unwrap(),
            "her own note is not a change to the board she just reviewed"
        );

        // Somebody else writing on the task is.
        store
            .append_task_correction(
                task.id,
                "Spectrum is back on X4",
                &TaskActivityActor::worker(worker.id),
            )
            .unwrap();
        assert!(
            store.observe_queen_automation(112).unwrap(),
            "another worker's note is new evidence and wakes her"
        );
    }

    /// Work leaving her list is not work for her (ADR 0312). Any difference
    /// from the board she last looked at woke her, so what her own run had
    /// settled leaving the list started a run she closed in seconds.
    #[test]
    fn work_leaving_her_list_does_not_wake_her_but_its_return_does() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let blocked = |title: &str| {
            let task = store.create_task(title, "/workspace").unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap();
            store.transition_task(task.id, TaskState::Blocked).unwrap();
            task.id
        };
        let renewals = blocked("Check the certificate renewals fired");
        blocked("Waiting on Spectrum");
        store.set_queen_automation_enabled(true, 100).unwrap();
        let run = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, 102)
            .unwrap();
        store
            .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::NoAction, 110)
            .unwrap();

        // A date hold takes one off her list.
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET blocked_until = 130 WHERE id = ?1",
                [renewals.to_string()],
            )
            .unwrap();
        assert!(
            !store.observe_queen_automation(111).unwrap(),
            "less to do is nothing new"
        );

        // The hold passing brings it back for a reason: its date is part of
        // the entry (ADR 0320).
        assert!(
            store.observe_queen_automation(130).unwrap(),
            "work that comes back when its hold passes is new"
        );
    }

    /// Work that leaves her list and comes back as she saw it is not new (ADR
    /// 0320). One Awaiting release task did that four times in an hour, and
    /// each return woke her for a run that did nothing. The recheck still
    /// shows it.
    #[test]
    fn work_that_comes_back_as_she_saw_it_does_not_wake_her() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let task = store
            .create_task("Start the assigned task", "/workspace/petal")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        store.set_queen_automation_enabled(true, 100).unwrap();
        let run = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, 102)
            .unwrap();
        store
            .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::NoAction, 110)
            .unwrap();
        let hers = |now| store.queen_automation_status(now).unwrap().actionable_count;

        // Its worker starts, so it is not hers; then it stops again with the
        // task as it was.
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        assert_eq!(hers(111), 0);
        assert!(!store.observe_queen_automation(111).unwrap());
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = 112 WHERE session_id = ?1",
                [session.to_string()],
            )
            .unwrap();
        assert_eq!(hers(113), 1);
        assert!(
            !store.observe_queen_automation(113).unwrap(),
            "back as she saw it"
        );

        assert!(
            store
                .observe_queen_automation(110 + RECHECK_UNCHANGED_BOARD_SECONDS)
                .unwrap(),
            "the unchanged-board recheck still shows it to her"
        );
    }

    /// A worker resting on its own work is shown to her at the recheck, not
    /// woken for (ADR 0320). The first record still wakes her when she has
    /// never looked; one raised after her look waits for the recheck.
    #[test]
    fn a_new_stale_work_record_waits_for_the_recheck() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let mut tasks = Vec::new();
        for (name, last_moved) in [("Clover", 100), ("Petal", 500)] {
            let worker = store
                .create_worker(name, ProviderKind::ClaudeCode, "/workspace/w", false, 1)
                .unwrap();
            store
                .bind_worker_session(worker.id, WorkerSessionId::new())
                .unwrap();
            let task = store.create_task(name, "/workspace/w").unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap();
            store
                .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
                .unwrap();
            store.transition_task(task.id, TaskState::Active).unwrap();
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
                    rusqlite::params![task.id.to_string(), last_moved],
                )
                .unwrap();
            tasks.push(task.id);
        }
        let raise = |task, now| {
            let candidate = store
                .stale_owned_work_candidates(now, 600)
                .unwrap()
                .into_iter()
                .find(|candidate| candidate.task_id == task)
                .unwrap();
            store
                .record_stale_owned_work_attention(
                    &candidate,
                    now,
                    600,
                    crate::BackgroundWorkReading::NoneVisible,
                )
                .unwrap();
        };
        raise(tasks[0], 1_000);
        store.set_queen_automation_enabled(true, 1_001).unwrap();
        let run = store.claim_queen_automation(1_002).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, 1_003)
            .unwrap();
        store
            .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::NoAction, 1_010)
            .unwrap();

        raise(tasks[1], 1_200);
        assert_eq!(
            store
                .queen_automation_status(1_201)
                .unwrap()
                .actionable_count,
            2
        );
        assert!(
            !store.observe_queen_automation(1_201).unwrap(),
            "a new stale-work record alone does not wake her"
        );
        assert!(
            store
                .observe_queen_automation(1_010 + RECHECK_UNCHANGED_BOARD_SECONDS)
                .unwrap(),
            "the recheck shows it"
        );
    }

    /// A prerequisite finishing brings work back for a reason, so it is new to
    /// her although the work itself is as she saw it (ADR 0320). The hash of
    /// every prerequisite on the board did this, and moved with every upstream
    /// state and owner as well.
    #[test]
    fn work_whose_prerequisite_finished_is_new_to_her() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let consumer = store.create_task("Consumer", "/consumer").unwrap();
        store
            .transition_task(consumer.id, TaskState::Ready)
            .unwrap();
        store
            .transition_task(consumer.id, TaskState::Blocked)
            .unwrap();
        let contract = store.create_task("Contract", "/contract").unwrap();
        store
            .transition_task(contract.id, TaskState::Ready)
            .unwrap();
        store
            .transition_task(contract.id, TaskState::Active)
            .unwrap();
        store.set_queen_automation_enabled(true, 100).unwrap();
        let run = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, 102)
            .unwrap();
        store
            .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::NoAction, 110)
            .unwrap();

        // She holds it behind the contract, which then finishes off her list.
        store
            .add_task_prerequisite(
                consumer.id,
                contract.id,
                "Needs the contract",
                &TaskActivityActor::worker(queen.id),
                111,
            )
            .unwrap();
        assert!(!store.observe_queen_automation(112).unwrap());
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET state = 'completed' WHERE id = ?1",
                [contract.id.to_string()],
            )
            .unwrap();
        assert!(
            store.observe_queen_automation(113).unwrap(),
            "its prerequisite finishing is new"
        );
    }

    /// A Hive with Queen at rest and one worker, whose first review run has
    /// ended, for the wakes ADR 0328 leaves out.
    fn after_her_look(delivered_at: i64) -> (TaskStore, WorkerId, WorkerId, WorkerSessionId) {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        store
            .create_task("Waiting on Spectrum", "/workspace")
            .unwrap();
        store.set_queen_automation_enabled(true, 1).unwrap();
        look(&store, delivered_at);
        (store, queen.id, worker.id, session)
    }

    /// One whole review run of hers, and what on her list was new to her.
    fn look(store: &TaskStore, delivered_at: i64) -> Vec<String> {
        let run = store.claim_queen_automation(delivered_at).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, delivered_at)
            .unwrap();
        store
            .finish_queen_automation_run(
                &run.run_id,
                QueenAutomationOutcome::Incomplete,
                delivered_at,
            )
            .unwrap();
        run.woke_for
    }

    /// An alarm about a task whose own entry she has seen is not new work (ADR
    /// 0328): a review she had read woke her again when it had waited fifteen
    /// minutes. About a task that is not on her list, it still wakes her.
    #[test]
    fn an_alarm_wakes_her_only_for_a_task_that_is_not_on_her_list() {
        let (store, _, _, session) = after_her_look(100);
        let task = store
            .create_task("Show the translated page", "/workspace")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, session).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.transition_task(task.id, TaskState::Review).unwrap();
        assert!(store.observe_queen_automation(101).unwrap());
        let woke_for = look(&store, 102);
        assert_eq!(woke_for.len(), 1, "{woke_for:?}");
        assert!(woke_for[0].starts_with(&format!("{}:review:", task.id)));

        let now = 4_000_000_000;
        let review = store
            .reviewed_work_without_evidence_candidates(now, 60)
            .unwrap()
            .remove(0);
        store
            .record_reviewed_work_without_evidence_attention(&review, now, 60)
            .unwrap();
        let board = actionable_fingerprint(&store.connection().unwrap(), 103)
            .unwrap()
            .0;
        assert!(
            board.contains("attention:reviewed_work_without_evidence_attention:"),
            "the premise: the alarm is on her list"
        );
        assert!(
            !store.observe_queen_automation(103).unwrap(),
            "she has seen the review it is about"
        );

        for (kind, wakes) in [
            ("worker_filed_draft", false),
            ("evidenced_work_not_closed", false),
            ("owned_work_worker_exited", true),
            ("blocked_work_unattended", true),
        ] {
            let alarm = format!("attention:{kind}_attention:a1:t1:7");
            assert_eq!(
                holds_something_new(&format!("2|t1:review:4::0|{alarm}"), "1|t1:review:4::0"),
                wakes,
                "{kind}, about a task she has seen"
            );
            assert!(
                holds_something_new(&format!("1|{alarm}"), "0|"),
                "{kind}, about a task that is not on her list"
            );
        }
    }

    /// A task its worker hands over, with the handoff typed to her at 102.
    fn typed_handoff(
        store: &TaskStore,
        session: WorkerSessionId,
        state: TaskState,
        note: &str,
    ) -> TaskId {
        let task = started(store, session);
        hand_over(store, session, task, state, note);
        task
    }

    fn started(store: &TaskStore, session: WorkerSessionId) -> TaskId {
        let task = store
            .create_task("Show the translated page", "/workspace")
            .unwrap()
            .id;
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task(task, session).unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        task
    }

    fn hand_over(
        store: &TaskStore,
        session: WorkerSessionId,
        task: TaskId,
        state: TaskState,
        note: &str,
    ) {
        store
            .transition_worker_task(task, state, note, session)
            .unwrap();
        let handoff = store.claim_task_outcomes(101).unwrap().remove(0);
        store.complete_task_outcome(&handoff.id, 102).unwrap();
    }

    fn correct(store: &TaskStore, task: TaskId, worker: WorkerId) {
        store
            .append_task_correction(
                task,
                "The Spanish page is wrong",
                &TaskActivityActor::worker(worker),
            )
            .unwrap();
    }

    fn file_card(
        store: &TaskStore,
        task: TaskId,
        worker: WorkerId,
    ) -> swarm_domain::DecisionRequestId {
        store
            .create_command_request(
                &crate::NewDecisionRequest {
                    requesting_worker_id: worker,
                    task_id: Some(task),
                    kind: swarm_domain::DecisionRequestKind::Approval,
                    urgency: swarm_domain::DecisionUrgency::Normal,
                    title: "Run the reviewed release once",
                    summary: "One release of the reviewed work.",
                    reason: "Queen reviewed the work.",
                    risk: "",
                    evidence: "",
                    suggested_action: "",
                    allowed_actions: &[],
                    operator_actions: &[],
                    questions: &[],
                    deadline: None,
                    requested_command: Some("./release.sh --once"),
                    requested_script: None,
                },
                &[],
            )
            .unwrap()
            .id
    }

    fn put_to_sleep(store: &TaskStore, session: WorkerSessionId) {
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = 1 WHERE session_id = ?1",
                [session.to_string()],
            )
            .unwrap();
    }

    /// A handoff Swarm typed to her is not typed to her again as a review run
    /// (ADR 0328). One queued before it arrived closes itself; until it has
    /// arrived, and after anybody else writes on the task, the run stands.
    #[test]
    fn a_handoff_typed_to_her_does_not_wake_her_as_well() {
        let (store, _, worker, session) = after_her_look(100);
        let task = started(&store, session);
        store
            .transition_worker_task(task, TaskState::Review, "Built and pushed.", session)
            .unwrap();
        let handoff = store.claim_task_outcomes(101).unwrap().remove(0);
        assert!(
            store.observe_queen_automation(101).unwrap(),
            "still on its way, so the review wakes her"
        );
        store.complete_task_outcome(&handoff.id, 102).unwrap();
        assert!(
            store.claim_queen_automation(103).unwrap().is_none(),
            "she has it, so the queued run closes itself"
        );
        assert!(!store.observe_queen_automation(104).unwrap());

        correct(&store, task, worker);
        assert!(
            store.observe_queen_automation(105).unwrap(),
            "what was written after it is new"
        );
    }

    /// What a handoff says is all she was given: a task that has moved on
    /// while it was being typed is new as it stands now.
    #[test]
    fn a_handoff_typed_after_its_task_moved_on_says_nothing_of_where_it_is_now() {
        let (store, _, _, session) = after_her_look(100);
        let task = started(&store, session);
        store
            .transition_worker_task(task, TaskState::Review, "Built and pushed.", session)
            .unwrap();
        let handoff = store.claim_task_outcomes(101).unwrap().remove(0);
        put_to_sleep(&store, session);
        store.transition_task(task, TaskState::Ready).unwrap();
        assert!(store.complete_task_outcome(&handoff.id, 102).unwrap());
        assert!(
            store.observe_queen_automation(103).unwrap(),
            "it is hers to wake the worker for"
        );
    }

    /// One that reaches her inside a run is still seen when that run finishes
    /// on the board it was claimed with, which held the task as a draft.
    #[test]
    fn a_handoff_typed_during_her_run_is_seen_when_the_run_ends() {
        let (store, _, worker, session) = after_her_look(100);
        let task = store
            .create_task("Show the translated page", "/workspace")
            .unwrap()
            .id;
        assert!(store.observe_queen_automation(101).unwrap());
        let run = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, 101)
            .unwrap();
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task(task, session).unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        hand_over(&store, session, task, TaskState::Review, "Built.");
        store
            .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::Incomplete, 103)
            .unwrap();
        assert!(!store.observe_queen_automation(104).unwrap());

        correct(&store, task, worker);
        assert!(store.observe_queen_automation(105).unwrap());
    }

    /// A handoff of work that something still holds is not hers yet, so it
    /// wakes her when that clears, whatever clears it (ADR 0320, 0328): a date
    /// passing, a prerequisite finishing and one being removed write nothing
    /// on the task.
    #[test]
    fn a_held_handoff_typed_to_her_wakes_her_when_what_holds_it_clears() {
        for clears in ["date", "finished", "removed"] {
            let (store, _, _, session) = after_her_look(100);
            let upstream = store.create_task("The contract", "/contract").unwrap().id;
            store.transition_task(upstream, TaskState::Ready).unwrap();
            store.transition_task(upstream, TaskState::Active).unwrap();
            let task = started(&store, session);
            if clears == "date" {
                store
                    .transition_worker_task(task, TaskState::Blocked, "After the switch.", session)
                    .unwrap();
                store
                    .connection()
                    .unwrap()
                    .execute(
                        "UPDATE tasks SET blocked_until = 200 WHERE id = ?1",
                        [task.to_string()],
                    )
                    .unwrap();
                let handoff = store.claim_task_outcomes(101).unwrap().remove(0);
                store.complete_task_outcome(&handoff.id, 102).unwrap();
            } else {
                store
                    .add_task_prerequisite(
                        task,
                        upstream,
                        "Needs the contract",
                        &TaskActivityActor::operator(),
                        100,
                    )
                    .unwrap();
                hand_over(&store, session, task, TaskState::Review, "Built.");
            }
            assert!(
                !store.observe_queen_automation(103).unwrap(),
                "the premise: it is held"
            );

            if clears == "finished" {
                store.transition_task(upstream, TaskState::Review).unwrap();
                store
                    .transition_task(upstream, TaskState::Completed)
                    .unwrap();
            } else if clears == "removed" {
                store
                    .connection()
                    .unwrap()
                    .execute(
                        "UPDATE tasks SET removed_at = 150 WHERE id = ?1",
                        [upstream.to_string()],
                    )
                    .unwrap();
            }
            assert!(
                store.observe_queen_automation(200).unwrap(),
                "what held it cleared: {clears}"
            );
        }
    }

    /// A command card she grants wakes her when it is filed (ADR 0158),
    /// whatever she has seen of its task: filing one writes nothing on it
    /// (ADR 0328). So does the next one on the same task.
    #[test]
    fn a_command_card_wakes_her_on_a_task_she_has_seen() {
        let store = TaskStore::in_memory().unwrap();
        let tomorrow: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+1 day')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let outside =
            format!("Waiting on: App Review\nNeeds: the build approved\nRecheck: {tomorrow}");
        for (state, note) in [
            (TaskState::Review, "Built and pushed."),
            (TaskState::Blocked, outside.as_str()),
        ] {
            let (store, queen, worker, session) = after_her_look(100);
            store.set_queen_grants(true, 10).unwrap();
            let task = typed_handoff(&store, session, state, note);
            assert!(!store.observe_queen_automation(103).unwrap(), "{state}");

            for at in [110, 120] {
                let card = file_card(&store, task, worker);
                assert!(
                    store.observe_queen_automation(at).unwrap(),
                    "a card filed at {at} on {state} work"
                );
                let woke_for = look(&store, at + 1);
                assert!(
                    woke_for
                        .iter()
                        .any(|entry| entry == &format!("card:{card}")),
                    "{woke_for:?}"
                );
                assert!(
                    !store.observe_queen_automation(at + 2).unwrap(),
                    "she has seen it"
                );
                store
                    .grant_command_as_queen(queen, card, "Reviewed the release and its checks.")
                    .unwrap();
                assert!(
                    !store.observe_queen_automation(at + 4).unwrap(),
                    "her own grant is not news to her"
                );
            }
        }
    }

    /// One card linked to two tasks is one thing to grant. With an entry for
    /// each task, what she had seen kept only one of them, and the other woke
    /// her again after every run until the card was settled.
    #[test]
    fn a_card_on_two_tasks_wakes_her_once() {
        let (store, _, worker, session) = after_her_look(100);
        store.set_queen_grants(true, 10).unwrap();
        let [first, second] = [(); 2]
            .map(|()| typed_handoff(&store, session, TaskState::Review, "Built and pushed."));
        assert!(!store.observe_queen_automation(103).unwrap());
        let card = file_card(&store, first, worker);
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO task_decision_links(task_id, decision_id, reason, actor_kind, created_at)
                 VALUES (?1, ?2, 'Ships both', 'operator', 104)",
                [second.to_string(), card.to_string()],
            )
            .unwrap();

        assert!(store.observe_queen_automation(105).unwrap());
        assert_eq!(look(&store, 106), [format!("card:{card}")]);
        assert!(!store.observe_queen_automation(107).unwrap());
    }

    /// Her own move is not news to her (ADR 0328): a draft she makes Ready for
    /// a worker that is asleep comes back to her list as Ready. Somebody
    /// else's word on it is, and so is a worker that goes to sleep after it,
    /// also on work whose handoff was typed to her before she sent it back.
    #[test]
    fn her_own_move_does_not_wake_her() {
        for (handed_over, asleep_at_her_move, worker_writes, wakes) in [
            (false, true, false, false),
            (false, true, true, true),
            (false, false, false, true),
            (true, false, false, true),
        ] {
            let (store, queen, worker, session) = after_her_look(100);
            let task = if handed_over {
                typed_handoff(&store, session, TaskState::Review, "Built and pushed.")
            } else {
                let task = store.create_task("Route me", "/workspace").unwrap().id;
                assert!(store.observe_queen_automation(101).unwrap());
                look(&store, 102);
                task
            };
            if asleep_at_her_move {
                put_to_sleep(&store, session);
            }
            store
                .transition_task_with_note_as(
                    task,
                    TaskState::Ready,
                    "Clear scope.",
                    &TaskActivityActor::worker(queen),
                )
                .unwrap();
            if !handed_over {
                store
                    .assign_task_to_worker_as(task, worker, &TaskActivityActor::system())
                    .unwrap();
            }
            store
                .queen_has_seen_her_move(task, TaskState::Ready, 103)
                .unwrap();
            if !asleep_at_her_move {
                assert!(
                    !store.observe_queen_automation(104).unwrap(),
                    "the premise: its worker is awake to take it"
                );
                put_to_sleep(&store, session);
            }
            if worker_writes {
                correct(&store, task, worker);
            }
            let board = actionable_fingerprint(&store.connection().unwrap(), 105)
                .unwrap()
                .0;
            assert!(
                board.contains(&format!("{task}:ready:")),
                "the premise: it is on her list"
            );
            assert_eq!(
                store.observe_queen_automation(105).unwrap(),
                wakes,
                "handed over: {handed_over}, asleep at her move: {asleep_at_her_move}, its worker wrote: {worker_writes}"
            );
        }
    }

    /// What she has seen keeps one version of each entry, the newest first,
    /// and is bounded (ADR 0320). Within the caps, a count above the one she
    /// saw is work coming back; past them, it is all that shows new work.
    #[test]
    fn what_she_has_seen_is_one_version_per_entry_and_bounded() {
        assert_eq!(
            remembered(
                "2|a:ready:1::0|attention:k:x:a:5",
                "3|a:ready:0::0|b:blocked:4::0|message:m:c:uncertain:false"
            ),
            "2|a:ready:1::0|attention:k:x:a:5|b:blocked:4::0|message:m:c:uncertain:false"
        );
        let many = (0..2_000)
            .map(|n| format!("t{n}:ready:1::0"))
            .collect::<Vec<_>>()
            .join("|");
        let seen = remembered("1|new:ready:1::0", &format!("2000|{many}"));
        assert_eq!(fingerprint_parts(&seen).1.count(), MAX_REMEMBERED_ENTRIES);
        assert!(seen.starts_with("1|new:ready:1::0|t0:"), "{}", &seen[..40]);

        assert!(!holds_something_new("2|a|b", "1|a|b|c"));
        assert!(holds_something_new("300|a|b", "299|a|b"));
        assert!(holds_something_new("1|d", "1|a|b|c"));
        assert!(
            holds_something_new("2|a|card:c1", "1|a|card:c1"),
            "a card does not stand in for work the list was cut before"
        );
    }

    /// A draft filed and routed within two seconds woke her 24 seconds later,
    /// for a run she closed in four (ADR 0312). A run queued for work that left
    /// before it was delivered closes itself, and is not a look: the
    /// unchanged-board recheck keeps its time.
    #[test]
    fn a_run_whose_new_work_left_before_delivery_closes_itself() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let waiting = store
            .create_task("Waiting on Spectrum", "/workspace")
            .unwrap();
        store.transition_task(waiting.id, TaskState::Ready).unwrap();
        store
            .transition_task(waiting.id, TaskState::Blocked)
            .unwrap();
        store.set_queen_automation_enabled(true, 100).unwrap();
        let run = store.claim_queen_automation(101).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, 102)
            .unwrap();
        store
            .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::NoAction, 110)
            .unwrap();

        let draft = store
            .create_task("Sanitise the module HTML", "/workspace")
            .unwrap();
        assert!(
            store.observe_queen_automation(120).unwrap(),
            "new work wakes her"
        );
        store
            .transition_task(draft.id, TaskState::Abandoned)
            .unwrap();
        assert!(
            store.claim_queen_automation(122).unwrap().is_none(),
            "what woke her is gone before it reached her"
        );
        assert_eq!(
            store.queen_run_history(200, 10).unwrap().records.len(),
            1,
            "she ran once"
        );
        assert!(
            !store.observe_queen_automation(123).unwrap(),
            "the board is the one she saw"
        );

        assert!(
            store
                .observe_queen_automation(110 + RECHECK_UNCHANGED_BOARD_SECONDS)
                .unwrap(),
            "the recheck counts from her own look at 110"
        );
        assert!(
            store
                .claim_queen_automation(110 + RECHECK_UNCHANGED_BOARD_SECONDS)
                .unwrap()
                .is_some(),
            "and a recheck is delivered"
        );
    }

    /// In the week of 2026-10-05 Queen ran 653 times, every run ending "needs
    /// operator". Seven of the nine blocked tasks were waiting on a date hold or
    /// an open prerequisite, so her count never reached zero and the
    /// unchanged-board recheck woke her every fifteen minutes.
    #[test]
    fn blocked_work_that_cannot_move_wakes_her_only_when_it_can() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let blocked = |title: &str| {
            let task = store.create_task(title, "/workspace").unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap();
            store.transition_task(task.id, TaskState::Blocked).unwrap();
            task.id
        };
        let held = blocked("Check the certificate renewals fired");
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET blocked_until = 50000 WHERE id = ?1",
                [held.to_string()],
            )
            .unwrap();
        let phase_f = blocked("SOA Phase F");
        let phase_e = store.create_task("SOA Phase E", "/workspace").unwrap();
        store.transition_task(phase_e.id, TaskState::Ready).unwrap();
        store
            .transition_task(phase_e.id, TaskState::Active)
            .unwrap();
        store
            .add_task_prerequisite(
                phase_f,
                phase_e.id,
                "F follows E",
                &TaskActivityActor::operator(),
                100,
            )
            .unwrap();
        store.set_queen_automation_enabled(true, 100).unwrap();
        let counted = |now| {
            actionable_fingerprint(&store.connection().unwrap(), now)
                .unwrap()
                .1
        };

        assert_eq!(counted(200), 0, "nothing on this board can move");
        assert!(!store.observe_queen_automation(200).unwrap());
        assert!(
            !store
                .observe_queen_automation(200 + RECHECK_UNCHANGED_BOARD_SECONDS * 4)
                .unwrap(),
            "and the unchanged-board recheck has nothing to look at"
        );

        // Phase E finishing is what lets Phase F move, and that wakes her.
        store
            .transition_task(phase_e.id, TaskState::Review)
            .unwrap();
        store
            .transition_task(phase_e.id, TaskState::Completed)
            .unwrap();
        assert!(
            store.observe_queen_automation(4_000).unwrap(),
            "the prerequisite finishing is a change"
        );
        let run = store.claim_queen_automation(4_000).unwrap().unwrap();
        assert_eq!(run.actionable_count, 1, "Phase F, not the date-held task");
        store
            .complete_queen_automation_delivery(&run.run_id, 4_001)
            .unwrap();
        store
            .transition_task(phase_f, TaskState::Abandoned)
            .unwrap();
        store
            .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::NoAction, 4_010)
            .unwrap();
        assert_eq!(counted(49_999), 0);
        assert!(!store.observe_queen_automation(49_999).unwrap());

        // So does the date passing.
        assert_eq!(counted(50_000), 1);
        assert!(
            store.observe_queen_automation(50_000).unwrap(),
            "the date hold expiring is a change"
        );
    }

    /// A draft behind unfinished work is not Queen's (ADR 0135), so it must not
    /// keep the count above zero either, or the unchanged-board recheck wakes
    /// her every fifteen minutes to an empty review focus. A prerequisite that
    /// will never finish holds nothing, and the draft is hers again.
    #[test]
    fn a_draft_behind_unfinished_work_wakes_her_only_when_she_can_triage_it() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let draft = store
            .create_task("Fixture follow-up", "/workspace")
            .unwrap();
        let upstream = store.create_task("Fixture contract", "/workspace").unwrap();
        for state in [TaskState::Ready, TaskState::Active] {
            store.transition_task(upstream.id, state).unwrap();
        }
        store
            .add_task_prerequisite(
                draft.id,
                upstream.id,
                "The follow-up builds on the contract",
                &TaskActivityActor::operator(),
                100,
            )
            .unwrap();
        let counted = || {
            actionable_fingerprint(&store.connection().unwrap(), 200)
                .unwrap()
                .1
        };
        assert_eq!(
            counted(),
            0,
            "the draft waits on work that can still finish"
        );

        store
            .transition_task(upstream.id, TaskState::Abandoned)
            .unwrap();
        assert_eq!(
            counted(),
            1,
            "an abandoned prerequisite never finishes, so the draft is Queen's to re-route"
        );
        assert_eq!(
            store.get_task(draft.id).unwrap().next_move_owner,
            swarm_domain::NextMoveOwner::Queen,
            "and the board agrees with the wake count"
        );
    }

    /// ADR 0119. A typed wait names who must act, so it is not Queen's until
    /// it clears: an operator action until Done, an outside or date wait until
    /// its time. The Spectrum outage task was re-read every 15 minutes because
    /// nothing said this.
    #[test]
    fn a_typed_wait_that_has_not_cleared_does_not_wake_her() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "RCG Networks",
                ProviderKind::ClaudeCode,
                "/workspace",
                false,
                1,
            )
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let block = |title: &str, note: &str| {
            let task = store.create_task(title, "/workspace").unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap();
            store.assign_task_to_worker(task.id, worker.id).unwrap();
            store.transition_task(task.id, TaskState::Active).unwrap();
            store
                .transition_task_with_note(task.id, TaskState::Blocked, note)
                .unwrap();
            task.id
        };
        let now: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap();
        let operator = block(
            "SOA Phase E",
            "Waiting on: operator\nNeeds: Sign in to the Entra portal",
        );
        let recheck = now + 2 * 86_400;
        block(
            "Spectrum outage",
            &format!(
                "Waiting on: Spectrum\nNeeds: X4 back\nRecheck: {}",
                swarm_domain::format_rfc3339_seconds(recheck)
            ),
        );
        block(
            "Check the renewals",
            &format!(
                "Blocked until: {}",
                swarm_domain::format_rfc3339_seconds(now + 10 * 86_400)
            ),
        );
        let counted = |at| {
            actionable_fingerprint(&store.connection().unwrap(), at)
                .unwrap()
                .1
        };
        assert_eq!(counted(now), 0, "none of the three is Queen's yet");
        assert_eq!(
            counted(recheck),
            1,
            "the outside wait's recheck time arriving makes it a move to make"
        );

        store.complete_operator_wait(operator, now).unwrap();
        assert_ne!(
            store.get_task(operator).unwrap().state,
            TaskState::Blocked,
            "Done brought it back"
        );
    }

    /// The one place this differs from reassessment, on purpose: a prerequisite
    /// that was abandoned will never finish, so the work waiting on it needs
    /// Queen to re-route it rather than wait.
    #[test]
    fn a_prerequisite_that_was_abandoned_does_not_hold_work() {
        let store = TaskStore::in_memory().unwrap();
        let consumer = store.create_task("Consumer", "/workspace").unwrap();
        store
            .transition_task(consumer.id, TaskState::Ready)
            .unwrap();
        store
            .transition_task(consumer.id, TaskState::Blocked)
            .unwrap();
        let upstream = store.create_task("Upstream", "/workspace").unwrap();
        store
            .transition_task(upstream.id, TaskState::Ready)
            .unwrap();
        store
            .transition_task(upstream.id, TaskState::Active)
            .unwrap();
        store
            .add_task_prerequisite(
                consumer.id,
                upstream.id,
                "Consumer follows upstream",
                &TaskActivityActor::operator(),
                10,
            )
            .unwrap();
        assert_eq!(
            actionable_fingerprint(&store.connection().unwrap(), 20)
                .unwrap()
                .1,
            0
        );

        store
            .transition_task(upstream.id, TaskState::Abandoned)
            .unwrap();

        assert_eq!(
            actionable_fingerprint(&store.connection().unwrap(), 20)
                .unwrap()
                .1,
            1,
            "work behind an abandoned prerequisite is Queen's to re-route"
        );
    }

    /// The gate still earns its keep: an empty board stays quiet however long
    /// it has been, so this cannot become a timer that wakes her for nothing.
    #[test]
    fn an_empty_board_never_wakes_her_however_stale_the_verdict() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.set_queen_automation_enabled(true, 100).unwrap();

        assert!(
            !store
                .observe_queen_automation(100 + RECHECK_UNCHANGED_BOARD_SECONDS * 10)
                .unwrap()
        );
    }

    /// "The queen sat idle all night." She had 22 drafts in front of her, the
    /// oldest five days old, and was woken for none of them — a draft was not
    /// actionable, so a board full of un-triaged work read as an empty board.
    ///
    /// Deciding about a draft is the review. If it does not wake her, nothing
    /// does: no one else promotes a draft, and the fingerprint gate means an
    /// unchanged board never asks twice.
    /// Queen was sent to review "4 actionable records" that were not four and
    /// were not actionable: the run was requested at 21:14 and delivered at
    /// 15:20 the next day, and the prompt carried the count from queue time.
    /// One of the four had been completed hours earlier.
    #[test]
    fn the_prompt_counts_the_board_as_it_is_at_delivery_not_as_it_was_when_queued() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let first = store
            .create_task_with_details("Triage me", "", TaskPriority::Normal, "/workspace")
            .unwrap();
        store
            .create_task_with_details("And me", "", TaskPriority::Normal, "/workspace")
            .unwrap();
        let status = store.set_queen_automation_enabled(true, 100).unwrap();
        assert_eq!(status.state, QueenAutomationState::Queued);

        // Time passes before Queen is free to take it, and one of them is dealt
        // with meanwhile.
        store
            .remove_task_as(
                first.id,
                &swarm_domain::TaskActivityActor::worker(queen.id),
                "No work: handled already",
            )
            .unwrap();

        let delivery = store.claim_queen_automation(200).unwrap().unwrap();
        assert_eq!(
            delivery.actionable_count, 1,
            "the prompt must name the board Queen will actually find"
        );
    }

    /// The same staleness taken to its end: everything the run was queued for
    /// was handled while it waited. Waking Queen to review nothing is the "she
    /// says she is buzzing and her terminal is idle" complaint.
    #[test]
    fn a_self_triggered_run_whose_work_was_all_handled_closes_itself_rather_than_waking_her() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let task = store
            .create_task_with_details("Triage me", "", TaskPriority::Normal, "/workspace")
            .unwrap();
        assert_eq!(
            store.set_queen_automation_enabled(true, 100).unwrap().state,
            QueenAutomationState::Queued
        );
        store
            .remove_task_as(
                task.id,
                &swarm_domain::TaskActivityActor::worker(queen.id),
                "No work: handled already",
            )
            .unwrap();

        assert!(
            store.claim_queen_automation(200).unwrap().is_none(),
            "a run with nothing left to review must not be delivered"
        );
        let status = store.queen_automation_status(201).unwrap();
        assert_eq!(
            status.state,
            QueenAutomationState::Completed,
            "and it must close itself rather than sit queued forever"
        );

        // An operator asking directly is a different thing. An empty board is
        // not a reason to refuse them: they may want her to look at something
        // Swarm does not count as actionable.
        store.request_queen_automation_run(300).unwrap();
        assert!(
            store.claim_queen_automation(301).unwrap().is_some(),
            "a manual request reaches Queen whatever the board looks like"
        );
    }

    #[test]
    fn a_draft_is_work_queen_has_not_decided_about_yet_so_it_wakes_her() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store
            .create_task_with_details("Triage me", "", TaskPriority::Normal, "/workspace")
            .unwrap();

        let status = store.set_queen_automation_enabled(true, 100).unwrap();

        assert_eq!(
            status.state,
            QueenAutomationState::Queued,
            "a draft nobody has decided about has to reach Queen"
        );
        let delivery = store.claim_queen_automation(101).unwrap().unwrap();
        assert_eq!(delivery.actionable_count, 1);
    }

    #[test]
    fn opt_in_queues_changed_work_and_defers_while_operator_is_engaged() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        let task = store
            .create_task_with_details("Route this", "", TaskPriority::Normal, "/workspace")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        let status = store.set_queen_automation_enabled(true, 100).unwrap();
        assert_eq!(status.state, QueenAutomationState::Queued);
        let device = swarm_domain::PresenceDeviceId::new();
        store
            .renew_worker_engagement(session, Some(device), 100, 300)
            .unwrap();
        assert!(store.claim_queen_automation(101).unwrap().is_none());
        store.release_worker_engagement(session, device).unwrap();
    }

    #[test]
    fn acknowledged_run_enforces_presence_policy_until_queen_finishes_exact_marker() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.request_queen_automation_run(10).unwrap();
        let delivery = store.claim_queen_automation(11).unwrap().unwrap();
        assert!(
            store
                .complete_queen_automation_delivery(&delivery.run_id, 12)
                .unwrap()
        );
        assert!(
            store
                .queen_automation_permits(QueenActionClass::Coordinate, 13)
                .unwrap()
        );
        assert!(
            !store
                .queen_automation_permits(QueenActionClass::ModifyWorkspace, 13)
                .unwrap()
        );
        assert_eq!(
            store
                .finish_queen_automation_run(&delivery.run_id, QueenAutomationOutcome::NoAction, 14)
                .unwrap(),
            QueenAutomationFinish::Closed(QueenAutomationOutcome::NoAction)
        );
        assert!(
            store
                .queen_automation_permits(QueenActionClass::ExternalSideEffect, 15)
                .unwrap()
        );
    }

    #[test]
    fn api_interrupted_delivery_becomes_uncertain_without_replay() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        store.request_queen_automation_run(10).unwrap();
        store.claim_queen_automation(11).unwrap().unwrap();
        assert_eq!(store.recover_inflight_queen_automation().unwrap(), 1);
        assert_eq!(
            store.queen_automation_status(12).unwrap().state,
            QueenAutomationState::Uncertain
        );
        assert!(store.claim_queen_automation(12).unwrap().is_none());
    }

    /// The third trapdoor. `recover_inflight_queen_automation` marks a run
    /// uncertain whenever the API restarts — which now happens on every app
    /// update — while Queen's session survives it, because the terminal host is
    /// a separate service. She finishes the review she was actually given and
    /// the finish used to be refused, leaving the run permanently unclosable
    /// and its stale fingerprint re-triggering it.
    #[test]
    fn a_run_whose_marker_went_uncertain_can_still_be_closed_by_queen() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        store.request_queen_automation_run(10).unwrap();
        let delivery = store.claim_queen_automation(11).unwrap().unwrap();

        // The API restarts underneath the run.
        assert_eq!(store.recover_inflight_queen_automation().unwrap(), 1);
        assert_eq!(
            store.queen_automation_status(12).unwrap().state,
            QueenAutomationState::Uncertain
        );

        // Queen, whose terminal never stopped, reports what she did.
        assert_eq!(
            store
                .finish_queen_automation_run(&delivery.run_id, QueenAutomationOutcome::NoAction, 13)
                .unwrap(),
            QueenAutomationFinish::Closed(QueenAutomationOutcome::NoAction),
            "Queen's own report is the evidence the delivery landed"
        );
        assert_eq!(
            store.queen_automation_status(14).unwrap().state,
            QueenAutomationState::Completed
        );
    }

    /// The trapdoor: one unsettleable run stopped automation for good.
    ///
    /// Uncertain has two exits and neither is guaranteed. The session ending is
    /// exact but an app reload does not end Queen's terminal, because the
    /// terminal host is a separate service. Reading the marker off her screen is
    /// exact but it scrolls away. Meanwhile `observe_queen_automation` refuses
    /// to queue while a run is uncertain — so the ordinary case of a reload
    /// during a run left Queen never asked to look at the board again, with the
    /// board still filling and nothing raising an alarm.
    #[test]
    fn an_uncertain_run_nothing_could_settle_stops_blocking_automation() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        // Her terminal never ends, which is what a reload actually looks like.
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let task = store
            .create_task("Something to look at", "/workspace/petal")
            .unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        // Enabling observes the board, which already has work on it, so a run
        // is queued the ordinary way rather than by hand.
        store.set_queen_automation_enabled(true, 10).unwrap();
        store.claim_queen_automation(11).unwrap().unwrap();

        // The API restarts underneath the run, and nothing can settle it.
        assert_eq!(store.recover_inflight_queen_automation().unwrap(), 1);
        assert_eq!(
            store.queen_automation_status(12).unwrap().state,
            QueenAutomationState::Uncertain
        );
        assert!(
            !store.observe_queen_automation(13).unwrap(),
            "while it is genuinely fresh, uncertain must still hold automation back"
        );

        // Half an hour later it is abandoned rather than believed, and the
        // board — which still has work on it — gets looked at again.
        let later = 13 + ABANDON_UNSETTLED_UNCERTAIN_SECONDS;
        assert!(
            store.observe_queen_automation(later).unwrap(),
            "an unsettleable run must not block every future review"
        );
        let status = store.queen_automation_status(later).unwrap();
        assert_eq!(status.state, QueenAutomationState::Queued);
        assert_eq!(
            status.trigger,
            Some(QueenAutomationTrigger::ActionableWork),
            "the replacement is a fresh run, not a replay of the one that was lost"
        );
    }

    /// A run nobody was given cannot be closed by knowing its shape. The `run_id`
    /// is the token, and Queen only holds it because it was delivered to her.
    #[test]
    fn a_run_id_that_was_never_delivered_closes_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        store.request_queen_automation_run(10).unwrap();

        // And it says which of the reasons it was, rather than claiming no run
        // exists when one plainly does.
        let refused = store
            .finish_queen_automation_run("not-a-run", QueenAutomationOutcome::NoAction, 11)
            .unwrap();
        assert!(
            matches!(refused, QueenAutomationFinish::DifferentRun { .. }),
            "an id from an older turn must be told which run is current: {refused:?}"
        );
    }

    #[test]
    fn an_uncertain_review_on_a_live_terminal_can_be_settled_by_reading_it() {
        // Observed 2026-08-19: a review went uncertain at 22:59 and was still
        // parked ninety minutes later. The session it was written to never
        // ended, so the resume-on-ended-session rule correctly did not fire,
        // and nothing else could move it. Uncertain means Swarm could not
        // confirm the review arrived — not that it failed — and the terminal it
        // was written to can be read.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.request_queen_automation_run(10).unwrap();
        let claimed = store.claim_queen_automation(11).unwrap().unwrap();
        store
            .fail_queen_automation_delivery(&claimed.run_id, 12, QueenAutomationFailure::Uncertain)
            .unwrap();

        // The live session is offered for checking, with the run it belongs to.
        let pending = store.uncertain_queen_delivery().unwrap();
        assert_eq!(pending, Some((claimed.run_id.clone(), session)));

        assert!(
            store
                .confirm_queen_automation_delivered(&claimed.run_id, session, 13)
                .unwrap()
        );
        let status = store.queen_automation_status(14).unwrap();
        assert_eq!(status.state, QueenAutomationState::Running);
        assert_eq!(status.delivered_at, Some(13));
    }

    #[test]
    fn settling_is_keyed_on_the_exact_run_and_session() {
        // A marker from an older run sitting in the same scrollback must not
        // resolve a newer one, and a different terminal proves nothing about
        // this delivery.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.request_queen_automation_run(10).unwrap();
        let claimed = store.claim_queen_automation(11).unwrap().unwrap();
        store
            .fail_queen_automation_delivery(&claimed.run_id, 12, QueenAutomationFailure::Uncertain)
            .unwrap();

        assert!(
            !store
                .confirm_queen_automation_delivered("some-older-run", session, 13)
                .unwrap()
        );
        assert!(
            !store
                .confirm_queen_automation_delivered(&claimed.run_id, WorkerSessionId::new(), 13)
                .unwrap()
        );
        assert_eq!(
            store.queen_automation_status(14).unwrap().state,
            QueenAutomationState::Uncertain
        );
    }

    #[test]
    fn a_review_on_an_ended_terminal_is_not_offered_for_reading() {
        // That case resumes on its own, because a terminal that no longer
        // exists cannot be read from.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.request_queen_automation_run(10).unwrap();
        let claimed = store.claim_queen_automation(11).unwrap().unwrap();
        store
            .fail_queen_automation_delivery(&claimed.run_id, 12, QueenAutomationFailure::Uncertain)
            .unwrap();
        store.release_worker_session(session).unwrap();

        assert_eq!(store.uncertain_queen_delivery().unwrap(), None);
    }

    #[test]
    fn an_already_migrated_database_still_gains_the_delivery_session_column() {
        // The column was first added inside the migration that creates this
        // table, which every installed database had already passed. Fresh
        // databases gained it and installed ones did not, so it was queried in
        // production before it existed and every Queen automation read failed
        // until a forward step was added. Only a step reaches both.
        let store = TaskStore::in_memory().unwrap();
        store
            .connection()
            .unwrap()
            .execute_batch(
                "ALTER TABLE queen_automation DROP COLUMN delivery_session_id;
                 PRAGMA user_version = 72;",
            )
            .unwrap();
        // Exercise this forward step directly: relabeling today's complete
        // schema as v72 is not a v72 fixture and replays unrelated migrations
        // against tables that already exist.
        {
            let mut connection = store.connection().unwrap();
            let transaction = connection.transaction().unwrap();
            migrate_queen_delivery_session(&transaction).unwrap();
            migrate_queen_delivery_session(&transaction).unwrap();
            let version: i64 = transaction
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(version, QUEEN_DELIVERY_SESSION_SCHEMA_VERSION);
            transaction.commit().unwrap();
        }

        let has_column: bool = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('queen_automation') WHERE name = 'delivery_session_id')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(has_column, "an installed database must gain the column too");
        // And the query that failed in production now works.
        assert!(store.queen_automation_status(10).is_ok());
    }

    #[test]
    fn a_review_written_to_an_ended_queen_terminal_resumes_without_an_operator() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        let requested = store.request_queen_automation_run(10).unwrap();
        let run_id = requested.run_id.unwrap();
        store.claim_queen_automation(11).unwrap().unwrap();
        assert_eq!(store.recover_inflight_queen_automation().unwrap(), 1);
        assert_eq!(
            store.queen_automation_status(12).unwrap().state,
            QueenAutomationState::Uncertain
        );

        // The old process is gone. Preserve its review identity rather than
        // claiming its message was unread or its partial work never happened.
        store.release_worker_session(session).unwrap();
        let resumed = store.queen_automation_status(13).unwrap();

        assert_eq!(resumed.state, QueenAutomationState::Queued);
        assert_eq!(resumed.run_id.as_deref(), Some(run_id.as_str()));
    }

    #[test]
    fn engine_replacement_requeues_confirmed_review_without_api_restart() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let old_session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, old_session).unwrap();
        let run = store
            .request_queen_automation_run(10)
            .unwrap()
            .run_id
            .unwrap();
        store.claim_queen_automation(11).unwrap().unwrap();
        store.complete_queen_automation_delivery(&run, 12).unwrap();
        assert_eq!(
            store.queen_automation_status(13).unwrap().state,
            QueenAutomationState::Running
        );
        assert!(store.claim_queen_automation(13).unwrap().is_none());

        store.release_worker_session(old_session).unwrap();
        let replacement = WorkerSessionId::new();
        store.bind_worker_session(queen.id, replacement).unwrap();
        // No recover_inflight_queen_automation call: the API did not restart.
        for now in [14, 15] {
            let status = store.queen_automation_status(now).unwrap();
            assert_eq!(status.state, QueenAutomationState::Queued);
            assert_eq!(status.run_id.as_deref(), Some(run.as_str()));
            assert_eq!(status.attempts, 0);
            assert_eq!(status.delivered_at, None);
        }
        let delivery = store.claim_queen_automation(16).unwrap().unwrap();
        assert_eq!(delivery.run_id, run);
        assert_eq!(delivery.session_id, replacement);
        assert!(store.claim_queen_automation(16).unwrap().is_none());
        store.complete_queen_automation_delivery(&run, 17).unwrap();
        store
            .finish_queen_automation_run(&run, QueenAutomationOutcome::Completed, 18)
            .unwrap();
        store.release_worker_session(replacement).unwrap();
        assert_eq!(
            store.queen_automation_status(19).unwrap().state,
            QueenAutomationState::Completed
        );
    }

    #[test]
    fn api_restart_preserves_a_confirmed_review_on_the_same_live_session() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let requested = store.request_queen_automation_run(10).unwrap();
        let original_run_id = requested.run_id.unwrap();
        let delivery = store.claim_queen_automation(11).unwrap().unwrap();
        assert!(
            store
                .complete_queen_automation_delivery(&delivery.run_id, 12)
                .unwrap()
        );

        assert_eq!(store.recover_inflight_queen_automation().unwrap(), 0);
        let interrupted = store.queen_automation_status(13).unwrap();
        assert_eq!(interrupted.state, QueenAutomationState::Running);
        assert_eq!(
            interrupted.run_id.as_deref(),
            Some(original_run_id.as_str())
        );

        assert!(store.claim_queen_automation(14).unwrap().is_none());
        assert_eq!(
            store
                .request_queen_automation_run(14)
                .unwrap()
                .run_id
                .as_deref(),
            Some(original_run_id.as_str())
        );
        assert!(
            !store
                .queen_automation_permits(QueenActionClass::ExternalSideEffect, 14)
                .unwrap()
        );
        assert_eq!(
            store
                .finish_queen_automation_run(
                    &original_run_id,
                    QueenAutomationOutcome::Completed,
                    15
                )
                .unwrap(),
            QueenAutomationFinish::Closed(QueenAutomationOutcome::Completed)
        );
    }

    #[test]
    fn api_restart_does_not_preserve_a_confirmed_review_without_its_live_session() {
        for missing_identity in [false, true] {
            let store = TaskStore::in_memory().unwrap();
            let queen = store.ensure_queen("/workspace/queen").unwrap();
            let session = WorkerSessionId::new();
            store.bind_worker_session(queen.id, session).unwrap();
            store.request_queen_automation_run(10).unwrap();
            let delivery = store.claim_queen_automation(11).unwrap().unwrap();
            store
                .complete_queen_automation_delivery(&delivery.run_id, 12)
                .unwrap();
            if missing_identity {
                store
                    .connection()
                    .unwrap()
                    .execute(
                        "UPDATE queen_automation SET delivery_session_id = NULL WHERE id = 1",
                        [],
                    )
                    .unwrap();
            } else {
                store.release_worker_session(session).unwrap();
                store
                    .bind_worker_session(queen.id, WorkerSessionId::new())
                    .unwrap();
            }
            assert_eq!(store.recover_inflight_queen_automation().unwrap(), 1);
            assert_eq!(store.recover_inflight_queen_automation().unwrap(), 0);
            let state: String = store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT state FROM queen_automation WHERE id = 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(state, "uncertain");
        }
    }

    #[test]
    fn operator_retry_preserves_interrupted_run_identity_until_queen_finishes() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let requested = store.request_queen_automation_run(10).unwrap();
        let original_run_id = requested.run_id.unwrap();
        let claimed = store.claim_queen_automation(11).unwrap().unwrap();
        assert_eq!(claimed.run_id, original_run_id);
        assert_eq!(store.recover_inflight_queen_automation().unwrap(), 1);

        let resumed = store.request_queen_automation_run(12).unwrap();
        assert_eq!(resumed.state, QueenAutomationState::Queued);
        assert_eq!(resumed.run_id.as_deref(), Some(original_run_id.as_str()));
        assert_eq!(resumed.attempts, 0);

        let retried = store.claim_queen_automation(13).unwrap().unwrap();
        assert_eq!(retried.run_id, original_run_id);
        assert!(
            store
                .complete_queen_automation_delivery(&original_run_id, 14)
                .unwrap()
        );
        assert_eq!(
            store
                .finish_queen_automation_run(
                    &original_run_id,
                    QueenAutomationOutcome::Completed,
                    15,
                )
                .unwrap(),
            QueenAutomationFinish::Closed(QueenAutomationOutcome::Completed)
        );
        assert_eq!(
            store.queen_automation_status(16).unwrap().state,
            QueenAutomationState::Completed
        );
    }

    #[test]
    fn current_stale_attention_enters_the_bounded_queen_review_fingerprint() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Clover",
                ProviderKind::ClaudeCode,
                "/workspace/clover",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let task = store
            .create_task("Finish the release", "/workspace/clover")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET updated_at = 100 WHERE id = ?1",
                [task.id.to_string()],
            )
            .unwrap();
        let candidate = store
            .stale_owned_work_candidates(1_000, 600)
            .unwrap()
            .pop()
            .unwrap();
        store
            .record_stale_owned_work_attention(
                &candidate,
                1_000,
                600,
                crate::BackgroundWorkReading::NoneVisible,
            )
            .unwrap();

        let status = store.set_queen_automation_enabled(true, 1_001).unwrap();
        assert_eq!(status.actionable_count, 1);
        assert_eq!(status.state, QueenAutomationState::Queued);

        store
            .transition_task_with_note(task.id, TaskState::Review, "Ready")
            .unwrap();
        assert!(store.current_coordinator_attention(0).unwrap().is_empty());
        let status = store.queen_automation_status(1_002).unwrap();
        assert_eq!(status.actionable_count, 1);
    }

    #[test]
    fn delivered_ready_work_not_started_enters_and_leaves_the_queen_review_fingerprint() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let task = store
            .create_task("Start the delivered task", "/workspace/petal")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        let dispatch = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap()
            .remove(0);
        store
            .complete_task_dispatch(&dispatch.assignment_id, dispatch.generation, 101)
            .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET updated_at = 90 WHERE id = ?1",
                [task.id.to_string()],
            )
            .unwrap();
        let candidate = store
            .assigned_ready_work_not_started_candidates(401, 300)
            .unwrap()
            .pop()
            .unwrap();
        store
            .record_assigned_ready_work_not_started_attention(&candidate, 401, 300)
            .unwrap();

        let status = store.set_queen_automation_enabled(true, 402).unwrap();
        assert_eq!(status.actionable_count, 1);
        assert_eq!(status.state, QueenAutomationState::Queued);

        // Not while its worker stands at a prompt (ADR 0272).
        let woken_for = || store.queen_automation_status(402).unwrap().actionable_count;
        store
            .sync_permission_prompts(
                &[crate::SeenPrompt {
                    worker_id: worker.id,
                    tool: None,
                    no_at: None,
                }],
                &[],
                402,
            )
            .unwrap();
        assert_eq!(woken_for(), 0);
        store
            .sync_permission_prompts(&[], &[worker.id], 402)
            .unwrap();
        assert_eq!(woken_for(), 1);

        store.transition_task(task.id, TaskState::Active).unwrap();
        assert!(store.current_coordinator_attention(0).unwrap().is_empty());
        assert_eq!(
            store.queen_automation_status(403).unwrap().actionable_count,
            0
        );
    }

    #[test]
    fn exited_worker_owned_work_enters_and_leaves_the_queen_review_fingerprint() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Aster",
                ProviderKind::ClaudeCode,
                "/workspace/aster",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let task = store
            .create_task("Recover interrupted work", "/workspace/aster")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET updated_at = 100 WHERE id = ?1",
                [task.id.to_string()],
            )
            .unwrap();
        assert!(store.release_worker_session(session).unwrap());
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = 400 WHERE session_id = ?1",
                [session.to_string()],
            )
            .unwrap();
        let candidate = store
            .exited_worker_owned_work_candidates(700, 300)
            .unwrap()
            .pop()
            .unwrap();
        store
            .record_exited_worker_owned_work_attention(&candidate, 700, 300)
            .unwrap();

        let status = store.set_queen_automation_enabled(true, 701).unwrap();
        assert_eq!(status.actionable_count, 1);
        assert_eq!(status.state, QueenAutomationState::Queued);

        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        assert!(store.current_coordinator_attention(0).unwrap().is_empty());
        assert_eq!(
            store.queen_automation_status(702).unwrap().actionable_count,
            0
        );
    }

    /// The operator kept seeing "Queen needs you", opened her, and found
    /// nothing. Her own panel said "0 worker cases needing judgment" while the
    /// card said she had filed a request and stopped. Re-running reproduced it.
    ///
    /// The claim was never checked against anything. "I need the operator" is a
    /// statement about something they can act on, so it only holds while
    /// something is actually waiting for them.
    #[test]
    fn queen_cannot_report_needing_the_operator_with_nothing_waiting() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.request_queen_automation_run(10).unwrap();
        let delivery = store.claim_queen_automation(11).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&delivery.run_id, 12)
            .unwrap();

        assert_eq!(
            store
                .finish_queen_automation_run(
                    &delivery.run_id,
                    QueenAutomationOutcome::NeedsOperator,
                    13,
                )
                .unwrap(),
            QueenAutomationFinish::Closed(QueenAutomationOutcome::NoAction)
        );

        // The run finished — it really did happen — but it does not leave a
        // request behind that nobody can find.
        let status = store.queen_automation_status(14).unwrap();
        assert_eq!(status.state, QueenAutomationState::Completed);
        assert_eq!(status.outcome, Some(QueenAutomationOutcome::NoAction));
    }

    /// And when something genuinely is waiting, the claim stands.
    #[test]
    fn queen_reports_needing_the_operator_when_her_request_is_pending() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store
            .create_decision_request(&crate::NewDecisionRequest {
                requesting_worker_id: queen.id,
                task_id: None,
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Which repository owns this?",
                summary: "Two repositories both look like the owner of this work.",
                reason: "The change touches both.",
                risk: "",
                evidence: "",
                suggested_action: "Route to the platform repository",
                allowed_actions: &["Route to the platform repository".to_owned()],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        store.request_queen_automation_run(10).unwrap();
        let delivery = store.claim_queen_automation(11).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&delivery.run_id, 12)
            .unwrap();

        store
            .finish_queen_automation_run(
                &delivery.run_id,
                QueenAutomationOutcome::NeedsOperator,
                13,
            )
            .unwrap();

        let status = store.queen_automation_status(14).unwrap();
        assert_eq!(status.outcome, Some(QueenAutomationOutcome::NeedsOperator));
    }

    /// The operator: "Public Website created a bunch of tasks and the queen
    /// never triggered to look. Doing it manually now."
    ///
    /// A worker filing work records an attention record Queen reads when she
    /// reviews — but what decides she should review at all is a separate
    /// fingerprint, and that carried its own copy of the predicate without the
    /// new kind. So the record existed, Queen could have read it, and nothing
    /// woke her. All three questions now read one definition.
    #[test]
    fn work_a_worker_files_is_enough_to_wake_queen() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        let worker = store
            .create_worker(
                "Public Website",
                ProviderKind::ClaudeCode,
                "/workspace/public-web",
                false,
                1,
            )
            .unwrap();
        let worker_session = WorkerSessionId::new();
        store
            .bind_worker_session(worker.id, worker_session)
            .unwrap();
        store.set_queen_automation_enabled(true, 9).unwrap();
        // Nothing outstanding: Queen has no reason to run.
        assert!(!store.observe_queen_automation(10).unwrap());

        let filed = store
            .create_task_with_details_as(
                "Sanitise the module HTML",
                "",
                TaskPriority::Normal,
                "/workspace/public-web",
                &TaskActivityActor::worker(worker.id),
            )
            .unwrap();
        store
            .record_worker_filed_draft_attention(filed.id, worker.id, worker_session)
            .unwrap();

        // Now she has a reason, and the trigger sees it.
        assert!(
            store.observe_queen_automation(11).unwrap(),
            "a worker filing work should wake Queen"
        );
    }

    /// Real Truth had Ready work assigned, its only session had ended a week
    /// earlier, and its wake had been attempted once and come back uncertain.
    /// A wake is queued at assignment and never again, and every detector
    /// begins from a live session — so nothing retried and nothing noticed.
    /// The work simply sat there, and Queen was not even told there was
    /// anything to look at.
    #[test]
    fn ready_work_whose_worker_never_woke_is_something_queen_should_see() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let queen_session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, queen_session).unwrap();
        let worker = store
            .create_worker(
                "Real Truth",
                ProviderKind::ClaudeCode,
                "/workspace/real-truth",
                false,
                1,
            )
            .unwrap();
        store.set_queen_automation_enabled(true, 9).unwrap();

        // Assigned while it was running, as assignment requires.
        let worker_session = WorkerSessionId::new();
        store
            .bind_worker_session(worker.id, worker_session)
            .unwrap();
        let task = store
            .create_task("Bring the staging slot current", "/workspace/real-truth")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, worker_session).unwrap();
        // Then it went away, and its wake came back uncertain.
        store.release_worker_session(worker_session).unwrap();

        // The worker is not running, so this work is going nowhere on its own.
        assert!(
            store.observe_queen_automation(11).unwrap(),
            "stranded ready work should be something Queen reviews"
        );
    }

    /// The same work, once its worker is actually running, is that worker's to
    /// get on with rather than something for Queen to re-examine.
    #[test]
    fn ready_work_with_a_running_worker_is_not_queens_to_chase() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let worker_session = WorkerSessionId::new();
        store
            .bind_worker_session(worker.id, worker_session)
            .unwrap();
        store.set_queen_automation_enabled(true, 9).unwrap();

        let task = store
            .create_task("Carry on with this", "/workspace/petal")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, worker_session).unwrap();

        assert!(!store.observe_queen_automation(11).unwrap());
    }

    /// Queen's terminal takes one paced write per pause, so the queue that has
    /// waited longest is told apart from the rest. On 2026-11-13 outcome
    /// reports and review runs took turns for most of an hour while a worker's
    /// message, older than both, waited behind them.
    #[test]
    fn queen_paced_waits_name_the_oldest_wait_in_each_queue() {
        let store = TaskStore::in_memory().unwrap();
        assert_eq!(
            store.queen_paced_waits(0).unwrap(),
            QueenPacedWaits::default()
        );
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let queen_session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, queen_session).unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let worker_session = WorkerSessionId::new();
        store
            .bind_worker_session(worker.id, worker_session)
            .unwrap();
        let task = store
            .create_task_with_details(
                "Polish mobile controls",
                "Keep voice dictation first class.",
                TaskPriority::High,
                "/workspace/petal",
            )
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, worker_session).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store
            .transition_worker_task(task.id, TaskState::Blocked, "Need a ruling", worker_session)
            .unwrap();
        let reported = store
            .queen_paced_waits(0)
            .unwrap()
            .oldest_outcome
            .expect("the blocked report waits for Queen");

        let message = |at: i64| {
            store
                .send_task_message(
                    task.id,
                    crate::MessageEnd::worker(worker.id),
                    crate::MessageEnd::queen(),
                    "Found a regression",
                    at,
                )
                .unwrap()
        };
        message(reported - 5);
        message(reported + 5);
        store
            .set_queen_automation_enabled(true, reported - 1)
            .unwrap();
        store.request_queen_automation_run(reported - 1).unwrap();
        let waits = store.queen_paced_waits(reported).unwrap();
        assert_eq!(
            waits,
            QueenPacedWaits {
                oldest_message: Some(reported - 5),
                oldest_outcome: Some(reported),
                review_requested_at: Some(reported - 1),
            }
        );
        assert!(waits.messages_before_outcomes());
        assert!(waits.message_before_review());

        store
            .renew_worker_engagement(queen_session, None, reported, 60)
            .unwrap();
        assert_eq!(
            store.queen_paced_waits(reported).unwrap().oldest_message,
            None,
            "a message the operator's engagement holds is not waiting on pacing"
        );
        assert_eq!(
            store
                .queen_paced_waits(reported + 61)
                .unwrap()
                .oldest_message,
            Some(reported - 5)
        );

        assert!(
            store
                .release_worker_session_because(queen_session, None)
                .unwrap()
        );
        assert_eq!(
            store.queen_paced_waits(reported).unwrap(),
            QueenPacedWaits::default(),
            "nothing is paced for a Queen with no live terminal"
        );
    }

    /// ⚠️ THE 2026-12-06 STALL. An outcome reported Blocked, then its task
    /// moved on, so it can never be claimed. It must not date the outcome
    /// queue: when it did, a newer outcome went ahead of an older message in
    /// every pass and took Queen's one write per pause, for hours.
    #[test]
    fn an_outcome_queen_can_never_take_does_not_put_outcomes_first() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let worker_session = WorkerSessionId::new();
        store
            .bind_worker_session(worker.id, worker_session)
            .unwrap();
        let blocked = |title: &str| {
            let task = store.create_task(title, "/workspace/petal").unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap();
            store.assign_task(task.id, worker_session).unwrap();
            store.transition_task(task.id, TaskState::Active).unwrap();
            store
                .transition_worker_task(
                    task.id,
                    TaskState::Blocked,
                    "Need a ruling",
                    worker_session,
                )
                .unwrap();
            task
        };
        let reported_at = |task: swarm_domain::TaskId| -> i64 {
            store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT a.occurred_at FROM task_outcome_deliveries o
                     JOIN task_activity a ON a.sequence = o.activity_sequence
                     WHERE o.task_id = ?1",
                    [task.to_string()],
                    |row| row.get(0),
                )
                .unwrap()
        };

        let moot = blocked("Settled since");
        // The live case: Queen moved the task on in the second its outcome was
        // being written, so the move's cleanup of queued outcomes missed it,
        // and the write's deferral then queued it again.
        let reported = reported_at(moot.id);
        let in_flight = store.claim_task_outcomes(reported).unwrap();
        assert_eq!(in_flight.len(), 1);
        store
            .transition_task(moot.id, TaskState::Abandoned)
            .unwrap();
        assert!(
            store
                .defer_task_outcome(&in_flight[0].id, reported)
                .unwrap()
        );
        // Reported hours ago, as the live one was.
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET occurred_at = occurred_at - 3600
                 WHERE sequence = (SELECT activity_sequence FROM task_outcome_deliveries
                                   WHERE task_id = ?1)",
                [moot.id.to_string()],
            )
            .unwrap();
        assert!(
            store.claim_task_outcomes(reported + 1).unwrap().is_empty(),
            "the claim never takes it"
        );
        assert_eq!(
            store.queen_paced_waits(0).unwrap().oldest_outcome,
            None,
            "so it is not waiting on Queen"
        );

        let live = blocked("Still blocked");
        let live_reported = reported_at(live.id);
        store
            .send_task_message(
                live.id,
                crate::MessageEnd::worker(worker.id),
                crate::MessageEnd::queen(),
                "Found a regression",
                live_reported - 5,
            )
            .unwrap();
        let waits = store.queen_paced_waits(live_reported).unwrap();
        assert_eq!(waits.oldest_outcome, Some(live_reported));
        assert!(
            waits.messages_before_outcomes(),
            "the older message goes ahead of the outcome Queen can take: {waits:?}"
        );
    }

    #[test]
    fn a_tie_or_a_newer_message_keeps_the_existing_order() {
        let at = |message, outcome, review| QueenPacedWaits {
            oldest_message: message,
            oldest_outcome: outcome,
            review_requested_at: review,
        };
        assert!(!at(Some(10), Some(10), Some(10)).messages_before_outcomes());
        assert!(!at(Some(10), Some(10), Some(10)).message_before_review());
        assert!(!at(Some(11), Some(10), Some(10)).messages_before_outcomes());
        assert!(!at(Some(11), Some(10), Some(10)).message_before_review());
        assert!(!at(None, Some(10), Some(10)).messages_before_outcomes());
        assert!(!at(Some(9), None, None).messages_before_outcomes());
        assert!(!at(Some(9), None, None).message_before_review());
        assert!(at(Some(9), Some(10), None).messages_before_outcomes());
        assert!(at(Some(9), None, Some(10)).message_before_review());
    }

    /// Attention honours the holds Queen's own list does (ADR 0241). At 00:20Z
    /// on 2026-12-11, 43 of the 52 rows waking her sat on Review or Blocked
    /// work behind an unfinished prerequisite, and she had finished 508 runs
    /// the day before with nothing she could do. Once the prerequisite finishes, they are hers.
    #[test]
    fn attention_on_work_behind_an_unfinished_prerequisite_waits_with_it() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Clover",
                ProviderKind::ClaudeCode,
                "/workspace/clover",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let upstream = store
            .create_task("Write the translations", "/workspace/other")
            .unwrap();
        store
            .transition_task(upstream.id, TaskState::Ready)
            .unwrap();
        // Routed, so the prerequisite itself is not Queen's either.
        store.assign_task(upstream.id, session).unwrap();
        let held = |title: &str, state: TaskState| {
            let task = store.create_task(title, "/workspace/clover").unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap();
            store.assign_task(task.id, session).unwrap();
            store.transition_task(task.id, TaskState::Active).unwrap();
            store
                .add_task_prerequisite(
                    task.id,
                    upstream.id,
                    "needs the translations",
                    &TaskActivityActor::operator(),
                    100,
                )
                .unwrap();
            store.transition_task(task.id, state).unwrap();
            task.id
        };
        let review = held("Show the translated page", TaskState::Review);
        let blocked = held("Seed the translated rows", TaskState::Blocked);
        let now = 4_000_000_000;
        let raise = || {
            for candidate in store
                .reviewed_work_without_evidence_candidates(now, 60)
                .unwrap()
            {
                store
                    .record_reviewed_work_without_evidence_attention(&candidate, now, 60)
                    .unwrap();
            }
            for candidate in store.unattended_block_candidates(now, 60).unwrap() {
                store
                    .record_unattended_block_attention(&candidate, now, 60)
                    .unwrap();
            }
        };
        let live = || {
            let mut kinds = store
                .current_coordinator_attention(now)
                .unwrap()
                .into_iter()
                .map(|attention| (attention.task_id.map(|id| id.to_string()), attention.kind))
                .collect::<Vec<_>>();
            kinds.sort();
            kinds
        };
        let count = || actionable_count(&store.connection().unwrap(), now).unwrap();

        raise();
        let raised: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM coordinator_actions WHERE kind IN
                     ('reviewed_work_without_evidence_attention','blocked_work_unattended_attention')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(raised, 2, "the detectors still notice both");
        assert_eq!(live(), Vec::new(), "neither is live while held");
        assert_eq!(count(), 0, "so neither wakes Queen");

        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            store.transition_task(upstream.id, state).unwrap();
        }
        raise();
        let mut expected = vec![
            (
                Some(review.to_string()),
                "reviewed_work_without_evidence_attention".to_owned(),
            ),
            (
                Some(blocked.to_string()),
                "blocked_work_unattended_attention".to_owned(),
            ),
        ];
        expected.sort();
        assert_eq!(
            live(),
            expected,
            "with the prerequisite done, both are hers"
        );
        assert!(count() >= 2, "and they wake her");
    }

    /// One task carrying a live row of `kind`, in a store of its own.
    fn carrying(
        kind: &str,
    ) -> (
        TaskStore,
        swarm_domain::WorkerId,
        WorkerSessionId,
        swarm_domain::TaskId,
    ) {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Clover",
                ProviderKind::ClaudeCode,
                "/workspace/clover",
                false,
                1,
            )
            .unwrap()
            .id;
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker, session).unwrap();
        let task = store
            .create_task("Show the page", "/workspace/clover")
            .unwrap()
            .id;
        if kind != "worker_filed_draft_attention" {
            store.transition_task(task, TaskState::Ready).unwrap();
            store.assign_task(task, session).unwrap();
            store.transition_task(task, TaskState::Active).unwrap();
        }
        let states: &[TaskState] = match kind {
            "worker_filed_draft_attention" | "owned_work_worker_exited_attention" => &[],
            "blocked_work_unattended_attention" => &[TaskState::Blocked],
            "merged_work_waiting_attention" => &[TaskState::Review, TaskState::AwaitingRelease],
            _ => &[TaskState::Review],
        };
        for state in states {
            store.transition_task(task, *state).unwrap();
        }
        match kind {
            "owned_work_worker_exited_attention" => {
                store.release_worker_session(session).unwrap();
            }
            "evidenced_work_not_closed_attention" => {
                store
                    .record_partial_task_deployment(task, "production", "main 1111aaaa", 1)
                    .unwrap();
            }
            _ => {}
        }
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO coordinator_actions
                     (id, idempotency_key, kind, worker_id, task_id, session_id,
                      evidence_revision, observed_age_seconds, state, reason,
                      finished_at, updated_at)
                 SELECT ?1, ?1, ?2, ?3, task.id, ?4, task.updated_at, 60, 'completed',
                        'Raised for the test', unixepoch(), unixepoch()
                 FROM tasks task WHERE task.id = ?5",
                rusqlite::params![
                    Uuid::now_v7().to_string(),
                    kind,
                    worker.to_string(),
                    session.to_string(),
                    task.to_string()
                ],
            )
            .unwrap();
        (store, worker, session, task)
    }

    /// What wakes Queen is what her run must cover (ADR 0241), so each kind
    /// needs a move that settles it. Merged work had none for its first day:
    /// 85 of 92 finishes on 2026-12-12 were incomplete over one task (ADR
    /// 0278). A kind added to the wake fails here until its move is named.
    #[test]
    fn every_attention_her_review_counts_has_a_move_that_settles_it() {
        let (_, after) = crate::coordinator::LIVE_ATTENTION_SOURCE
            .split_once("action.kind IN (")
            .unwrap();
        let (listed, _) = after.split_once(')').unwrap();
        let kinds = listed
            .split(',')
            .map(|kind| kind.trim().trim_matches('\''))
            .filter(|kind| !ATTENTION_COVERED_ELSEWHERE.contains(&format!("'{kind}'")))
            .collect::<Vec<_>>();
        assert_eq!(kinds.len(), 6, "{kinds:?}");
        for kind in kinds {
            let (store, worker, session, task) = carrying(kind);
            let run_id = start_review(&store, 100);
            let uncovered = || match store.queen_run_review_coverage(&run_id).unwrap() {
                swarm_domain::QueenReviewCoverage::Missing { task_ids } => task_ids.contains(&task),
                _ => false,
            };
            assert!(uncovered(), "the premise: {kind} is on her list");
            match kind {
                "worker_filed_draft_attention" => {
                    store.transition_task(task, TaskState::Ready).unwrap();
                    store.assign_task(task, session).unwrap();
                }
                "owned_work_worker_exited_attention" => {
                    store
                        .bind_worker_session(worker, WorkerSessionId::new())
                        .unwrap();
                }
                "reviewed_work_without_evidence_attention" => {
                    store
                        .transition_task(task, TaskState::AwaitingRelease)
                        .unwrap();
                }
                "evidenced_work_not_closed_attention" => {
                    store.transition_task(task, TaskState::Completed).unwrap();
                }
                "blocked_work_unattended_attention" | "merged_work_waiting_attention" => {
                    assert!(hold(&store, task, &run_id).unwrap().covers_wait, "{kind}");
                }
                other => panic!("say how Queen settles {other}"),
            }
            assert!(!uncovered(), "{kind} is settled by her move");
        }
    }

    /// Blocked work waiting on a pending ruling, or held to a later date, is
    /// not unattended (ADR 0241). Her wake count already left both out; the
    /// attention row let them back in.
    /// Finished work with its evidence recorded is Queen's to close, except
    /// while she has asked its worker something it has not answered: then the
    /// next move is the worker's, whatever row says the work is unclosed (ADR
    /// 0284). On 2026-12-12, 28 of her runs finished incomplete over such a
    /// review while her question waited for a busy worker.
    #[test]
    fn evidenced_work_waits_on_the_answer_its_worker_owes() {
        let (store, worker, _, task) = carrying("evidenced_work_not_closed_attention");
        let run_id = start_review(&store, 100);
        let uncovered = || match store.queen_run_review_coverage(&run_id).unwrap() {
            swarm_domain::QueenReviewCoverage::Missing { task_ids } => task_ids.contains(&task),
            _ => false,
        };
        assert!(uncovered(), "the premise: unclosed evidenced work is hers");
        let in_review = store.get_task(task).unwrap().updated_at;
        store
            .send_queen_worker_message(
                task,
                worker,
                swarm_domain::WorkerMessagePurpose::AssignedTask,
                "Does the live page show the new month names?",
                Some(true),
                in_review + 1,
            )
            .unwrap();
        assert!(
            !uncovered(),
            "her question hands the next move to the worker"
        );
        store
            .send_task_message(
                task,
                crate::MessageEnd::worker(worker),
                crate::MessageEnd::queen(),
                "Yes, all twelve.",
                in_review + 2,
            )
            .unwrap();
        assert!(uncovered(), "answered, it is hers to close again");
    }

    #[test]
    fn blocked_attention_waits_on_a_pending_ruling_and_a_later_date() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Clover",
                ProviderKind::ClaudeCode,
                "/workspace/clover",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let blocked = |title: &str| {
            let task = store.create_task(title, "/workspace/clover").unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap();
            store.assign_task(task.id, session).unwrap();
            store.transition_task(task.id, TaskState::Active).unwrap();
            store.transition_task(task.id, TaskState::Blocked).unwrap();
            task.id
        };
        let ruled = blocked("Pick the slot");
        let dated = blocked("Run it after the switch");
        let actions = vec!["staging".into(), "production".into()];
        let decision = store
            .create_decision_request(&crate::decisions::NewDecisionRequest {
                requesting_worker_id: worker.id,
                task_id: Some(ruled),
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Which slot?",
                summary: "Staging or production for the first run.",
                reason: "Both are plausible.",
                risk: "The wrong one is visible to customers.",
                evidence: "Both slots are healthy.",
                suggested_action: "staging",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        let now = 4_000_000_000;
        // The legacy date shape: a date on the row and no typed wait, later
        // than both this test's clock and the database's.
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET blocked_until = ?2 WHERE id = ?1",
                rusqlite::params![dated.to_string(), now + 86_400],
            )
            .unwrap();
        let raise = || {
            for candidate in store.unattended_block_candidates(now, 60).unwrap() {
                store
                    .record_unattended_block_attention(&candidate, now, 60)
                    .unwrap();
            }
        };
        let live = || {
            let mut ids = store
                .current_coordinator_attention(now)
                .unwrap()
                .into_iter()
                .filter(|attention| attention.kind == "blocked_work_unattended_attention")
                .filter_map(|attention| attention.task_id.map(|id| id.to_string()))
                .collect::<Vec<_>>();
            ids.sort();
            ids
        };

        raise();
        assert_eq!(live(), Vec::<String>::new(), "neither is live while held");
        assert_eq!(
            actionable_count(&store.connection().unwrap(), now).unwrap(),
            0
        );

        store
            .withdraw_decision_request(decision.id, worker.id, "Settled in chat.")
            .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET blocked_until = unixepoch() - 60 WHERE id = ?1",
                [dated.to_string()],
            )
            .unwrap();
        raise();
        let mut expected = vec![ruled.to_string(), dated.to_string()];
        expected.sort();
        assert_eq!(live(), expected, "each is unattended once its hold lifts");
    }

    /// A review Queen handed back is its worker's until the worker answers
    /// (ADR 0241). At 00:20Z on 2026-12-11 six such reviews woke her through
    /// the wake count and six more through "reviewed work without evidence",
    /// all while their next move named the worker.
    #[test]
    fn a_returned_review_wakes_her_again_only_once_its_worker_answers() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker(
                "Clover",
                ProviderKind::ClaudeCode,
                "/workspace/clover",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let task = store
            .create_task("Show the translated page", "/workspace/clover")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, session).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.transition_task(task.id, TaskState::Review).unwrap();
        let request = store
            .return_review_to_worker(task.id, "Which commit carries it?", 100)
            .unwrap();
        let now = 4_000_000_000;
        for candidate in store
            .reviewed_work_without_evidence_candidates(now, 60)
            .unwrap()
        {
            store
                .record_reviewed_work_without_evidence_attention(&candidate, now, 60)
                .unwrap();
        }
        let count = || actionable_count(&store.connection().unwrap(), now).unwrap();
        let reviewed_without_evidence = || {
            store
                .current_coordinator_attention(now)
                .unwrap()
                .into_iter()
                .filter(|attention| attention.kind == "reviewed_work_without_evidence_attention")
                .count()
        };

        assert_eq!(
            store.get_task(task.id).unwrap().next_move_owner,
            swarm_domain::NextMoveOwner::Worker,
            "the premise: the worker owes the answer"
        );
        assert_eq!(
            reviewed_without_evidence(),
            0,
            "no attention while it is owed"
        );
        assert_eq!(count(), 0, "so nothing wakes Queen");

        store
            .message_queen_from_worker(task.id, worker.id, "abc123", Some(&request.id), 101)
            .unwrap();
        assert_eq!(
            store.get_task(task.id).unwrap().next_move_owner,
            swarm_domain::NextMoveOwner::Queen
        );
        assert_eq!(
            count(),
            2,
            "the answered review is hers again, and so is its attention row"
        );
    }

    /// What woke her is what her run must cover (ADR 0241). Her finish was
    /// checked only against tasks whose next move names her: at 00:20Z on
    /// 2026-12-11 she was woken for 63 records with 0 naming her, and "no
    /// action" had been accepted 508 times the day before. Ready work on a stopped worker names the worker, and
    /// it wakes her because only she can get it going.
    #[test]
    fn a_run_that_leaves_what_woke_her_untouched_is_incomplete() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker(
                "Bramble",
                ProviderKind::ClaudeCode,
                "/workspace/bramble",
                false,
                1,
            )
            .unwrap();
        let worker_session = WorkerSessionId::new();
        store
            .bind_worker_session(worker.id, worker_session)
            .unwrap();
        let task = store
            .create_task("Bring the staging slot current", "/workspace/bramble")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, worker_session).unwrap();
        store.release_worker_session(worker_session).unwrap();
        assert_ne!(
            store.get_task(task.id).unwrap().next_move_owner,
            swarm_domain::NextMoveOwner::Queen,
            "the premise: nothing names her"
        );
        store.set_queen_automation_enabled(true, 9).unwrap();
        let review = |at: i64| {
            store.request_queen_automation_run(at).unwrap();
            let run = store.claim_queen_automation(at).unwrap().unwrap();
            store
                .complete_queen_automation_delivery(&run.run_id, at + 1)
                .unwrap();
            store
                .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::NoAction, at + 2)
                .unwrap()
        };

        assert_eq!(
            review(100),
            QueenAutomationFinish::Closed(QueenAutomationOutcome::Incomplete),
            "the stranded work she was woken for is not covered by saying nothing"
        );

        // She starts the worker: the work is its own again, and nothing is left.
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        assert_eq!(
            review(200),
            QueenAutomationFinish::Closed(QueenAutomationOutcome::NoAction)
        );
    }

    /// A message of hers that came back woke her, and a run over it is not
    /// covered until she reconciles it (ADR 0241 amendment). On 2026-12-11 five
    /// sat on closed tasks for up to four hours while "no action" was accepted.
    #[test]
    fn a_message_that_came_back_to_her_is_hers_to_reconcile() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker(
                "Bramble",
                ProviderKind::ClaudeCode,
                "/workspace/bramble",
                false,
                1,
            )
            .unwrap();
        let task = store
            .create_task("Tidy the changelog", "/workspace/bramble")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        let message = store
            .send_task_message(
                task.id,
                crate::MessageEnd::queen(),
                crate::MessageEnd::worker(worker.id),
                "Go ahead and merge it",
                10,
            )
            .unwrap()
            .id;
        store
            .transition_task(task.id, TaskState::Abandoned)
            .unwrap();
        assert!(store.claim_task_messages(20).unwrap().is_empty());
        store.set_queen_automation_enabled(true, 9).unwrap();
        let review = |at: i64| {
            store.request_queen_automation_run(at).unwrap();
            let run = store.claim_queen_automation(at).unwrap().unwrap();
            store
                .complete_queen_automation_delivery(&run.run_id, at + 1)
                .unwrap();
            let finish = store
                .finish_queen_automation_run(&run.run_id, QueenAutomationOutcome::NoAction, at + 2)
                .unwrap();
            (
                finish,
                store.queen_run_review_coverage(&run.run_id).unwrap(),
            )
        };

        assert_eq!(
            review(100),
            (
                QueenAutomationFinish::Closed(QueenAutomationOutcome::Incomplete),
                swarm_domain::QueenReviewCoverage::Missing {
                    task_ids: vec![task.id]
                }
            ),
            "the message that came back is named by its task"
        );

        assert!(
            store
                .reconcile_task_message(
                    &message,
                    None,
                    false,
                    "Its task was abandoned; nothing to resend.",
                    300
                )
                .unwrap()
        );
        assert_eq!(
            review(400).0,
            QueenAutomationFinish::Closed(QueenAutomationOutcome::NoAction)
        );
    }
}
