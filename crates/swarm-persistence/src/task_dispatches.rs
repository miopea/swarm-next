use std::{collections::HashSet, str::FromStr};

use rusqlite::{OptionalExtension, params};
use swarm_domain::{TaskDispatchState, TaskId, TaskPriority, WorkerId, WorkerSessionId};

use super::{TaskStore, TaskStoreError, insert_control_room_event};
use crate::ready_order::ready_place;
use swarm_domain::ControlRoomEventKind;

const MAX_DISPATCH_CLAIMS: i64 = 16;
/// The same ceiling the assign and transition paths enforce, so repairing a
/// queue cannot push it past a bound those paths respect.
const MAX_PENDING_DISPATCHES: i64 = 256;
/// How long a delivered briefing gets before the work it briefed stops holding
/// up the rest of that worker's queue.
///
/// A worker acting on a briefing leaves Ready within seconds, so this is not a
/// race against normal work: it is the line between "still reading it" and
/// abandoned. The stall that prompted it had been Ready for fifteen hours.
pub(crate) const ABANDONED_BRIEF_SECONDS: i64 = 30 * 60;
const MAX_DISPATCH_ATTEMPTS: i64 = 3;

pub(super) fn migrate_generation(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    if version >= super::TASK_DISPATCH_GENERATION_SCHEMA_VERSION {
        return Ok(());
    }
    let dispatches_exist: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
         WHERE type = 'table' AND name = 'task_dispatches')",
        [],
        |row| row.get(0),
    )?;
    let has_generation: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('task_dispatches')
         WHERE name = 'generation')",
        [],
        |row| row.get(0),
    )?;
    if dispatches_exist && !has_generation {
        transaction.execute_batch("ALTER TABLE task_dispatches ADD COLUMN generation INTEGER NOT NULL DEFAULT 0 CHECK(typeof(generation) = 'integer' AND generation >= 0);")?;
    }
    transaction.pragma_update(
        None,
        "user_version",
        super::TASK_DISPATCH_GENERATION_SCHEMA_VERSION,
    )
}

pub(super) fn migrate_queue_age(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    if version >= super::TASK_QUEUE_AGE_SCHEMA_VERSION {
        return Ok(());
    }
    let exists: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('task_dispatches') WHERE name = 'queue_entered_at')",
        [], |row| row.get(0),
    )?;
    if !exists {
        transaction.execute_batch(
            "ALTER TABLE task_dispatches ADD COLUMN queue_entered_at INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE task_dispatches ADD COLUMN queue_age_lower_bound INTEGER NOT NULL DEFAULT 0
             CHECK(queue_age_lower_bound IN (0, 1));
         UPDATE task_dispatches SET queue_entered_at = updated_at, queue_age_lower_bound = 1;",
        )?;
    }
    transaction.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS task_dispatch_queue_entered AFTER INSERT ON task_dispatches BEGIN
             UPDATE task_dispatches SET queue_entered_at = unixepoch(), queue_age_lower_bound = 0
             WHERE assignment_id = NEW.assignment_id;
         END;
         CREATE TRIGGER IF NOT EXISTS task_dispatch_queue_rearmed AFTER UPDATE OF generation ON task_dispatches
         WHEN NEW.generation <> OLD.generation BEGIN
             UPDATE task_dispatches SET queue_entered_at = unixepoch(), queue_age_lower_bound = 0
             WHERE assignment_id = NEW.assignment_id;
         END;",
    )?;
    transaction.pragma_update(None, "user_version", super::TASK_QUEUE_AGE_SCHEMA_VERSION)
}

/// One operator ruling, sized for a terminal line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskRuling {
    pub decision_id: String,
    /// What they chose, or the placeholder when they answered in words.
    pub resolution: String,
    /// True when `resolution` is the sentinel and the substance is in the
    /// decision's answers — the reader must go and look rather than quote it.
    pub answered_in_words: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskDispatch {
    pub assignment_id: String,
    pub generation: i64,
    pub task_id: TaskId,
    pub worker_id: WorkerId,
    pub session_id: WorkerSessionId,
    pub title: String,
    pub description: String,
    pub priority: TaskPriority,
    pub workspace: String,
    /// The operator's line about how this work should be approached. It governs
    /// the brief, so it travels with it.
    pub operator_instruction: String,
    /// The operator's ruling on THIS task, when one is recorded.
    ///
    /// Carried with the brief rather than left to be discovered. A worker whose
    /// task says "the operator must sign off" has to read that sign-off
    /// somewhere, and being told the id by a peer is exactly the relay such a
    /// gate forbids — so the board hands it over directly.
    ///
    /// Three parts: the id to verify against, the resolution, and whether that
    /// resolution is a pressed button or a placeholder standing in for typed
    /// words. Deliberately not the reason, risk or evidence, which are bounded
    /// at ten thousand characters EACH and would turn a brief into a wall.
    /// Every resolved decision on this task, NEWEST FIRST.
    ///
    /// All of them, not the newest one. An earlier version of this carried only
    /// the newest, on the reasoning that a later ruling supersedes an earlier
    /// one — which is true when an operator answers the SAME question twice and
    /// false when a task accumulates rulings on different questions.
    ///
    /// Both shapes exist in this Hive's own data. Task 01a0337e carries five
    /// decisions that are one negotiation, each summary naming the ruling it
    /// replaces, where the newest genuinely is the operative answer. Task
    /// 01a03952 carries two that share no subject — one approving a schema test,
    /// one ruling on historical rows, twenty-five hours apart — where picking the
    /// newest DROPPED AN OPERATOR APPROVAL the assigned worker was blocked on.
    ///
    /// Carrying all of them is right because the failure modes are not
    /// symmetric: a superfluous line costs a reader a second, and a missing
    /// authority reads as no authority. Brevity was never bought by picking one
    /// — it is bought by carrying only the id and the resolution and leaving out
    /// reason, risk and evidence, which are bounded at ten thousand characters
    /// EACH.
    pub operator_rulings: Vec<TaskRuling>,
    /// Who wrote in, when this work came from an email.
    ///
    /// A person waiting on a thread is part of the work, not metadata about it.
    /// A worker that is not told cannot know to answer them.
    pub email_requester: Option<String>,
    /// The Jira ticket this work came from (ADR 0177). Someone raised it and
    /// is waiting on the ticket, so the worker is told how its answer reaches
    /// them: drafted for the operator to post, not asked about and relayed.
    pub jira_issue_key: Option<String>,
    /// The operator's answer in their own words to the last thing this task
    /// waited on them for, when they answered it that way rather than with
    /// Done (ADR 0196). It is how the work goes on, so it travels with it.
    pub operator_wait_answer: Option<String>,
    /// Why the task was set aside after it started, when it was (ADR 0270).
    pub set_aside: Option<String>,
    /// The worker that started it and where its work is, when Queen returned it
    /// to shared work and this one has yet to start it (ADR 0316).
    pub handed_on: Option<crate::HandedOn>,
    /// Swarm starts this work Active as the brief lands, so the brief says the
    /// worker need not: shared work Swarm handed to the worker (ADR 0287), or
    /// work that came back from a wait set while it was Active (ADR 0302).
    pub starts_on_delivery: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskDispatchFailure {
    Retryable,
    Uncertain,
}

/// Why a briefing that is ready to send has not been sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchHold {
    /// Experimental providers wait for attended operation without consuming retries.
    ExperimentalDuringNightWatch,
    /// An explicitly recorded prerequisite has not completed.
    PrerequisiteUnresolved,
    /// A pending original or explicitly shared operator decision gates this task.
    OperatorDecisionPending,
    /// Somebody is using that terminal. Delivering would type into their work.
    OperatorInTheTerminal,
    /// The worker is already on something. Two briefs at once is two tasks.
    WorkerAlreadyWorking,
    /// Behind earlier Ready work for the same worker that has not been briefed
    /// yet. `blocked_by` names it.
    WaitingItsTurn,
    /// No durable task-order blocker is recorded. Runtime delivery safety is
    /// checked separately; absence of a blocker is not proof of a safe prompt.
    AwaitingSafeDelivery,
}

/// One briefing waiting, and what it is waiting on.
#[derive(Clone, Debug, serde::Serialize)]
pub struct HeldTaskDispatch {
    pub task_id: String,
    pub title: String,
    pub worker_id: String,
    pub worker_name: String,
    pub queued_at: i64,
    /// Older rows retain a known lower bound, never an invented exact age.
    pub queued_at_is_lower_bound: bool,
    pub reason: DispatchHold,
    /// The Active task or earlier Ready task responsible for this hold.
    /// Without it "waiting its turn" is unfalsifiable — sixteen briefings
    /// reported it at once on 2026-08-24 and it named nothing to look at.
    pub blocked_by: Option<String>,
    pub blocking_task_id: Option<String>,
    /// Latest uncleared prompt observation for this exact assignment,
    /// generation and live session. Historical evidence, not a fresh safety check.
    pub last_delivery_check: Option<String>,
    /// The prompt its worker stands at, which only the operator can answer.
    /// "Already working" is what such a worker reads as otherwise (ADR 0272).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_prompt: Option<crate::PermissionPrompt>,
}

impl TaskStore {
    /// Forgets unconfirmed briefings for work that has since moved on.
    ///
    /// "Swarm could not confirm this briefing landed" is a question about work
    /// that is still waiting to be done. Once the task has left ready or active
    /// — completed, blocked, sent to review, removed, or reassigned — the
    /// question is answered or moot, and the mark is telling the operator to go
    /// and check a terminal about something already finished.
    ///
    /// Nothing cleared these. The oldest observed was eight days old, against a
    /// task that had been completed, on a worker with no open work at all.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn forget_moot_unconfirmed_briefings(&self) -> Result<usize, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let forgotten = transaction.execute(
            "DELETE FROM task_dispatches
             WHERE state = 'uncertain'
               AND NOT EXISTS (
                   SELECT 1 FROM tasks t
                   JOIN task_assignments a
                       ON a.id = task_dispatches.assignment_id AND a.released_at IS NULL
                   WHERE t.id = task_dispatches.task_id
                     AND t.removed_at IS NULL
                     AND t.state IN ('ready', 'active')
               )",
            [],
        )?;
        if forgotten > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(forgotten)
    }

    /// Lists workers holding a briefing Swarm wrote but could not confirm.
    ///
    /// This is Swarm's own delivery evidence, not a reading of terminal
    /// content, so it stays inside the rule that worker attention never comes
    /// from guessing at what is on a screen.
    ///
    /// # Errors
    /// Returns a persistence or data-integrity error.
    pub fn workers_with_unconfirmed_delivery(&self) -> Result<HashSet<WorkerId>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare("SELECT DISTINCT worker_id FROM task_dispatches WHERE state = 'uncertain'")?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|result| -> Result<WorkerId, TaskStoreError> {
                let id = result?;
                WorkerId::from_str(&id).map_err(|_| {
                    TaskStoreError::IntegrityFailure("invalid dispatch worker identity".into())
                })
            })
            .collect()
    }

    /// Briefs Ready work that has a live assignment and has never been briefed.
    ///
    /// A briefing is created when work is assigned while Ready, and when work
    /// already assigned becomes Ready. Some work reaches Ready through neither
    /// — measured 2026-08-24, three tasks on one worker with a live assignment,
    /// a live session and no dispatch row at all. Undeliverable, and because
    /// queue order is decided on task position, they blocked every later task
    /// for that worker as well.
    ///
    /// Deliberately only work with no dispatch at all. A briefing that was
    /// delivered and ignored must not be sent again on every tick: that is a
    /// loop, and "Ready work whose delivered brief did not start" is already a
    /// coordination-attention case for Queen to judge.
    ///
    /// Run before every claim so it repairs the queue it is about to read,
    /// rather than needing a sweep somebody remembers to schedule.
    fn rebrief_ready_work_without_a_briefing(
        transaction: &rusqlite::Transaction<'_>,
    ) -> Result<usize, TaskStoreError> {
        let queued: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM task_dispatches WHERE state IN ('queued','dispatching')",
            [],
            |row| row.get(0),
        )?;
        if queued >= MAX_PENDING_DISPATCHES {
            return Ok(0);
        }
        Ok(transaction.execute(
            concat!(
                "INSERT INTO task_dispatches (assignment_id, task_id, worker_id, state)
             SELECT assignment.id, assignment.task_id, session.worker_id, 'queued'
             FROM task_assignments assignment
             JOIN tasks t ON t.id = assignment.task_id
             JOIN worker_sessions session
               ON session.session_id = assignment.worker_session_id
              AND session.ended_at IS NULL
             WHERE assignment.released_at IS NULL
               AND t.state = 'ready' AND t.removed_at IS NULL
               AND NOT EXISTS (
                   SELECT 1 FROM task_dispatches dispatch
                   WHERE dispatch.assignment_id = assignment.id
               )
             ORDER BY ",
                ready_place!("t"),
                ", t.id
             LIMIT ?1"
            ),
            [MAX_PENDING_DISPATCHES - queued],
        )?)
    }

    /// Atomically claims a bounded batch of current assignments whose worker is quiet.
    ///
    /// # Errors
    /// Returns a persistence or data-integrity error.
    /// Why each queued briefing is not being delivered.
    ///
    /// A briefing is held back while the operator is in that worker's terminal,
    /// and while the worker already has other Active work. Both are right —
    /// nobody wants a brief typed into a terminal a person is using, or two
    /// tasks started at once. Neither left any trace.
    ///
    /// Measured 2026-08-24: thirteen briefings six hours old, `attempts` still
    /// zero, nothing in the refusal ledger and nothing in the log, because a
    /// dispatch that is never claimed is never attempted and so never refused.
    /// From the board it was indistinguishable from a broken dispatcher, and
    /// the operator reasonably read it as Queen failing to route work.
    ///
    /// # Errors
    /// Returns an error when the dispatch queue cannot be read.
    pub fn held_task_dispatches(&self, now: i64) -> Result<Vec<HeldTaskDispatch>, TaskStoreError> {
        let connection = self.connection()?;
        let night_watch = super::presence::operator_presence_from_connection(&connection, now)?
            .mode
            == swarm_domain::PresenceMode::NightWatch;
        let mut statement = connection.prepare(concat!(
            "SELECT td.task_id, t.title, td.worker_id, w.name, td.queue_entered_at,
                    EXISTS(SELECT 1 FROM worker_engagements e
                           WHERE e.worker_id = td.worker_id AND e.expires_at > ?1) AS engaged,
                    active.title, earlier.title,
                    w.provider,
                    EXISTS(SELECT 1 FROM task_prerequisites p LEFT JOIN tasks upstream ON upstream.id = p.prerequisite_id
                           WHERE p.task_id = t.id AND (upstream.id IS NULL OR upstream.removed_at IS NOT NULL OR upstream.state != 'completed')),
                    active.id, earlier.id, td.queue_age_lower_bound,
                    EXISTS(SELECT 1 FROM decision_requests d WHERE d.state='pending'
                           AND d.id IN (SELECT decision_id FROM task_decision_membership WHERE task_id=t.id)),
                    (SELECT refusal.kind FROM coordinator_refusals refusal
                     JOIN task_assignments assignment ON assignment.id = td.assignment_id
                     JOIN worker_sessions session ON session.session_id = assignment.worker_session_id
                     WHERE refusal.subject = 'task-dispatch:' || td.assignment_id || ':' || td.generation
                       AND refusal.kind IN ('delivery_held_open_prompt', 'delivery_held_unsent_text')
                       AND refusal.worker_id = td.worker_id AND session.worker_id = td.worker_id
                       AND refusal.session_id = session.session_id AND session.ended_at IS NULL
                       AND assignment.released_at IS NULL AND refusal.cleared_at IS NULL
                     ORDER BY refusal.last_observed_at DESC, refusal.kind LIMIT 1),
                    prompt.opened_at, prompt.tool, prompt.no_at
             FROM task_dispatches td
             JOIN tasks t ON t.id = td.task_id
             JOIN worker_profiles w ON w.id = td.worker_id
             LEFT JOIN permission_prompts prompt ON prompt.worker_id = td.worker_id
             LEFT JOIN tasks active ON active.id = (
                 SELECT other.id FROM tasks other
                 WHERE other.assigned_worker_id = td.worker_id
                   AND other.state = 'active' AND other.removed_at IS NULL
                   AND other.id <> td.task_id
                 ORDER BY other.position, other.id LIMIT 1)
             LEFT JOIN tasks earlier ON earlier.id = (
                 SELECT prior.id FROM tasks prior
                 WHERE prior.assigned_worker_id = td.worker_id
                   AND prior.state = 'ready' AND prior.removed_at IS NULL
                   AND (", ready_place!("prior"), ", prior.id) < (", ready_place!("t"), ", t.id)
                   AND NOT EXISTS (
                       SELECT 1 FROM task_dispatches earlier_brief
                       WHERE earlier_brief.task_id = prior.id
                         AND earlier_brief.state IN ('delivered','uncertain')
                         AND earlier_brief.updated_at + ?2 <= ?1)
                 ORDER BY ", ready_place!("prior"), ", prior.id LIMIT 1)
             WHERE td.state = 'queued' AND t.removed_at IS NULL
               AND t.state IN ('ready', 'active')
             ORDER BY td.queue_entered_at, td.assignment_id",
        ))?;
        let rows = statement.query_map(params![now, ABANDONED_BRIEF_SECONDS], |row| {
            let engaged: bool = row.get(5)?;
            let active_title: Option<String> = row.get(6)?;
            let reason = if row.get::<_, bool>(13)? {
                DispatchHold::OperatorDecisionPending
            } else if row.get::<_, bool>(9)? {
                DispatchHold::PrerequisiteUnresolved
            } else if night_watch
                && !swarm_domain::ProviderKind::from_stored(&row.get::<_, String>(8)?)
                    .night_watch_approved()
            {
                DispatchHold::ExperimentalDuringNightWatch
            } else if engaged {
                DispatchHold::OperatorInTheTerminal
            } else if active_title.is_some() {
                DispatchHold::WorkerAlreadyWorking
            } else if row.get::<_, Option<String>>(11)?.is_some() {
                DispatchHold::WaitingItsTurn
            } else {
                DispatchHold::AwaitingSafeDelivery
            };
            let (blocked_by, blocking_task_id) = match reason {
                DispatchHold::WorkerAlreadyWorking => (active_title, row.get(10)?),
                DispatchHold::WaitingItsTurn => (row.get(7)?, row.get(11)?),
                _ => (None, None),
            };
            let since: Option<i64> = row.get(15)?;
            let tool = row.get(16)?;
            let no_at = row.get(17)?;
            Ok(HeldTaskDispatch {
                at_prompt: since.map(|since| crate::PermissionPrompt { tool, since, no_at }),
                task_id: row.get::<_, String>(0)?,
                title: row.get(1)?,
                worker_id: row.get::<_, String>(2)?,
                worker_name: row.get(3)?,
                queued_at: row.get(4)?,
                queued_at_is_lower_bound: row.get(12)?,
                blocked_by,
                blocking_task_id,
                last_delivery_check: row.get(14)?,
                reason,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Atomically claims a bounded batch of current assignments whose worker is quiet.
    ///
    /// # Errors
    /// Returns a persistence or data-integrity error.
    pub fn claim_task_dispatches(
        &self,
        now: i64,
        mid_turn: &std::collections::HashSet<WorkerSessionId>,
    ) -> Result<Vec<TaskDispatch>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let repointed = repoint_assignments_left_on_a_dead_session(&transaction)?;
        crate::ready_order::refresh_and_announce(&transaction, now)?;
        let rebriefed = Self::rebrief_ready_work_without_a_briefing(&transaction)?;
        // A briefing is TYPED INTO A LIVE TERMINAL. Arriving mid-turn it does
        // not queue, it interrupts -- and a worker that follows it abandons what
        // it was doing. The operator watched exactly that: "the queen will insert
        // comments into a working/active/buzzing worker instead of queueing
        // them", and D365 Solutions left the Customer Insights job they were
        // steering for a task that was sitting BLOCKED.
        //
        // Filtered here rather than in the SQL because provider activity is
        // in-memory rather than a column: it is inferred from what the terminal
        // is currently painting, and the process that knows is the API.
        //
        // Not claimed rather than claimed-and-skipped: an unclaimed briefing
        // stays queued and is simply offered again on the next pass, which is
        // the machinery that already exists for a held brief.
        let candidates = deliverable_briefings(&transaction, now)?
            .into_iter()
            .filter(|delivery| !mid_turn.contains(&delivery.session_id))
            .collect::<Vec<_>>();
        for delivery in &candidates {
            let updated = transaction.execute(
                "UPDATE task_dispatches SET state = 'dispatching', attempts = attempts + 1,
                     attempted_at = ?2, updated_at = ?2
                 WHERE assignment_id = ?1 AND state = 'queued' AND attempts < ?3",
                params![delivery.assignment_id, now, MAX_DISPATCH_ATTEMPTS],
            )?;
            if updated != 1 {
                return Err(TaskStoreError::IntegrityFailure(
                    "task dispatch claim lost atomic ownership".into(),
                ));
            }
        }
        // Internal claim ownership does not change the visible pending brief.
        // Actual assignment/briefing repairs still need a refresh, even when
        // the repaired worker is currently busy and cannot be claimed.
        if repointed > 0 || rebriefed > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(candidates)
    }

    /// Records an acknowledged task briefing.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn complete_task_dispatch(
        &self,
        assignment_id: &str,
        generation: i64,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        self.finish_task_dispatch(assignment_id, generation, now, None)
    }

    /// Records a definitive retryable failure or an ambiguous outcome.
    ///
    /// # Errors
    /// Returns a persistence or data-integrity error.
    pub fn fail_task_dispatch(
        &self,
        assignment_id: &str,
        generation: i64,
        now: i64,
        failure: TaskDispatchFailure,
    ) -> Result<bool, TaskStoreError> {
        self.finish_task_dispatch(assignment_id, generation, now, Some(failure))
    }

    /// Returns a claimed briefing to its durable queue without consuming an
    /// attempt when the provider is waiting for operator input.
    ///
    /// # Errors
    /// Returns a persistence or data-integrity error.
    pub fn defer_task_dispatch(
        &self,
        assignment_id: &str,
        generation: i64,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE task_dispatches
             SET state = 'queued', attempts = MAX(attempts - 1, 0), updated_at = ?2
             WHERE assignment_id = ?1 AND state = 'dispatching' AND generation = ?3",
            params![assignment_id, now, generation],
        )? == 1;
        // The same brief remains pending. The refusal owner publishes changed
        // reasons; retrying an unchanged hold is not new task progress.
        transaction.commit()?;
        Ok(changed)
    }

    fn finish_task_dispatch(
        &self,
        assignment_id: &str,
        generation: i64,
        now: i64,
        failure: Option<TaskDispatchFailure>,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let current: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_dispatches WHERE assignment_id = ?1 AND generation = ?2 AND state = 'dispatching')",
            params![assignment_id, generation], |row| row.get(0),
        )?;
        if !current {
            return Ok(false);
        }
        let (state, delivered_at) = match failure {
            None => (TaskDispatchState::Delivered.to_string(), Some(now)),
            Some(TaskDispatchFailure::Uncertain) => {
                (TaskDispatchState::Uncertain.to_string(), None)
            }
            Some(TaskDispatchFailure::Retryable) => {
                let attempts: i64 = transaction.query_row(
                    "SELECT attempts FROM task_dispatches
                     WHERE assignment_id = ?1 AND state = 'dispatching'",
                    [assignment_id],
                    |row| row.get(0),
                )?;
                (
                    if attempts >= MAX_DISPATCH_ATTEMPTS {
                        "uncertain"
                    } else {
                        "queued"
                    }
                    .into(),
                    None,
                )
            }
        };
        let changed = transaction.execute(
            "UPDATE task_dispatches SET state = ?2, delivered_at = ?3, updated_at = ?4
             WHERE assignment_id = ?1 AND state = 'dispatching'",
            params![assignment_id, state, delivered_at, now],
        )? == 1;
        if changed {
            if failure.is_none() {
                // The brief quoted the operator's last answer, so its worker
                // has now been told it (ADR 0327).
                let (task, worker) = transaction.query_row(
                    "SELECT task_id, worker_id FROM task_dispatches WHERE assignment_id = ?1",
                    [assignment_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )?;
                crate::untold_answers::tell(&transaction, &task, &worker)?;
            }
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Converts crash-interrupted task briefings to explicit, non-retrying uncertainty.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn recover_inflight_task_dispatches(&self) -> Result<usize, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE task_dispatches SET state = 'uncertain', updated_at = unixepoch()
             WHERE state = 'dispatching'",
            [],
        )?;
        if changed > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }
}
/// Points work at the session its worker is actually running.
///
/// Delivery requires the assignment's own session to be live. A deliberate stop
/// releases assignments as it goes, but a crash, a reboot, or a killed host
/// does not: the rows survive naming a session that will never come back, and
/// every briefing behind one is undeliverable for good. The startup sweep ends
/// those sessions and clears their engagements, but has never touched their
/// assignments.
///
/// Measured after an unplanned reboot on 2026-08-24: seventeen of eighteen
/// queued briefings, across four workers that were all up and running again on
/// new sessions. From the board it looked like every worker had gone quiet.
///
/// Re-pointing rather than releasing, because the work is still that worker's
/// and the briefing is still owed — releasing would drop both and leave the
/// task assigned with nothing queued. The assignment names where work is being
/// sent, not a record of where it was once sent; `task_activity` is the log.
///
/// Run before every claim, so a Hive repairs itself on the next tick rather
/// than needing its workers restarted a second time.
fn repoint_assignments_left_on_a_dead_session(
    transaction: &rusqlite::Transaction<'_>,
) -> Result<usize, TaskStoreError> {
    Ok(transaction.execute(
        "UPDATE task_assignments AS stranded
            SET worker_session_id = (
                SELECT live.session_id FROM worker_sessions live
                JOIN tasks task ON task.id = stranded.task_id
                WHERE live.worker_id = task.assigned_worker_id AND live.ended_at IS NULL
            )
          WHERE stranded.released_at IS NULL
            AND EXISTS (
                SELECT 1 FROM worker_sessions dead
                WHERE dead.session_id = stranded.worker_session_id
                  AND dead.ended_at IS NOT NULL
            )
            AND EXISTS (
                SELECT 1 FROM worker_sessions live
                JOIN tasks task ON task.id = stranded.task_id
                WHERE live.worker_id = task.assigned_worker_id AND live.ended_at IS NULL
            )",
        [],
    )?)
}

/// Every resolved decision on a task, newest first.
///
/// RESOLVED ONLY. A pending decision authorises nothing, and naming one in a
/// brief invites a worker to act on an expectation.
///
/// # Errors
/// Returns an error when the query fails.
fn resolved_rulings(
    transaction: &rusqlite::Transaction<'_>,
    task_id: &str,
) -> Result<Vec<TaskRuling>, TaskStoreError> {
    let mut statement = transaction.prepare(
        "SELECT d.id, d.resolution_action FROM decision_requests d
         WHERE d.task_id = ?1 AND d.state = 'resolved'
         ORDER BY d.resolved_at DESC, d.id DESC",
    )?;
    let rulings = statement
        .query_map([task_id], |row| {
            let resolution: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            Ok(TaskRuling {
                decision_id: row.get(0)?,
                answered_in_words: resolution == crate::INTERVIEW_ANSWERED_ACTION,
                resolution,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rulings)
}

/// The operator's answer in their own words to the last thing the task
/// waited on them for (ADR 0196). Only the last: a later wait they answered
/// with Done has moved the work on, and the history keeps every answer.
fn operator_wait_answer(
    transaction: &rusqlite::Transaction<'_>,
    task_id: &str,
) -> Result<Option<String>, TaskStoreError> {
    let answer = transaction
        .query_row(
            &format!(
                "SELECT answer FROM task_waits WHERE task_id = ?1
                 AND block_sequence = {}",
                crate::untold_answers::LAST_CLEARED_OPERATOR_WAIT
            ),
            [task_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?;
    Ok(answer.flatten())
}

/// The briefings that may be delivered right now, in queue order.
///
/// Split out of `claim_task_dispatches` only because the conditions and the
/// history behind each one no longer fit in one function.
fn deliverable_briefings(
    transaction: &rusqlite::Transaction<'_>,
    now: i64,
) -> Result<Vec<TaskDispatch>, TaskStoreError> {
    let night_watch = super::presence::operator_presence_from_connection(transaction, now)?.mode
        == swarm_domain::PresenceMode::NightWatch;
    let approved =
        swarm_domain::ProviderKind::NIGHT_WATCH_APPROVED.map(|provider| provider.to_string());
    let mut statement = transaction.prepare(concat!(
        "SELECT td.assignment_id, td.task_id, td.worker_id, a.worker_session_id,
                    t.title, t.description, t.priority, t.workspace, t.operator_instruction,
                    (SELECT COALESCE(NULLIF(link.sender_name, ''), link.sender_address)
                     FROM email_message_links link
                     WHERE link.task_id = t.id
                     ORDER BY link.received_at LIMIT 1), td.generation,
                    (SELECT jira.issue_key FROM jira_issue_links jira WHERE jira.task_id = t.id)
             FROM task_dispatches td
             JOIN task_assignments a ON a.id = td.assignment_id AND a.released_at IS NULL
             JOIN tasks t ON t.id = td.task_id
             JOIN worker_profiles provider ON provider.id = td.worker_id
             JOIN worker_sessions ws ON ws.session_id = a.worker_session_id
                 AND ws.worker_id = td.worker_id AND ws.ended_at IS NULL
             -- A briefing is owed for work that has already started, not
             -- only for work still waiting. Delivery runs on a timer, and a
             -- task can be started within a second of being assigned, so
             -- requiring 'ready' here stranded the briefing permanently:
             -- never claimed, never attempted, no error, and a woken worker
             -- sitting at a blank prompt.
             WHERE td.state = 'queued' AND t.removed_at IS NULL
               AND t.state IN ('ready', 'active')
               AND NOT EXISTS (
                   SELECT 1 FROM decision_requests d WHERE d.state='pending'
                     AND d.id IN (SELECT decision_id FROM task_decision_membership WHERE task_id=t.id)
               )
               AND NOT EXISTS (
                   SELECT 1 FROM task_prerequisites p LEFT JOIN tasks upstream ON upstream.id = p.prerequisite_id
                   WHERE p.task_id = t.id AND (upstream.id IS NULL OR upstream.removed_at IS NOT NULL OR upstream.state != 'completed')
               )
               AND (NOT ?4 OR provider.provider IN (?5, ?6))
               AND NOT EXISTS (
                   SELECT 1 FROM worker_engagements e
                   WHERE e.worker_id = td.worker_id AND e.expires_at > ?1
               )
               -- Other active work still holds a briefing back. The task
               -- being briefed does not count against itself.
               AND NOT EXISTS (
                   SELECT 1 FROM tasks active
                   WHERE active.assigned_worker_id = td.worker_id
                     AND active.state = 'active' AND active.removed_at IS NULL
                     AND active.id <> t.id
               )
               -- A worker with a check to read answers it first (ADR 0324).
               AND (t.state = 'active' OR NOT ", crate::check_hand_outs::has_a_check!("td.worker_id"), ")
               -- Queue order governs work that is waiting. Work already
               -- under way is not waiting its turn.
               -- A briefing already delivered holds the queue only while
               -- the worker could still be acting on it. Blocking on
               -- position with no time limit let one task that was briefed
               -- and never started hold up every later task for that
               -- worker indefinitely: measured at sixteen briefings queued
               -- behind five such tasks, none of them claimable, which
               -- read from outside as Queen refusing to route work.
               AND (t.state = 'active' OR NOT EXISTS (
                   SELECT 1 FROM tasks earlier
                   WHERE earlier.assigned_worker_id = td.worker_id
                     AND earlier.state = 'ready' AND earlier.removed_at IS NULL
                     AND ", ready_place!("earlier"), " < ", ready_place!("t"), "
                     AND NOT EXISTS (
                         SELECT 1 FROM task_dispatches earlier_brief
                         WHERE earlier_brief.task_id = earlier.id
                           AND earlier_brief.state IN ('delivered','uncertain')
                           AND earlier_brief.updated_at + ?3 <= ?1
                     )
               ))
             ORDER BY t.state = 'ready', ", ready_place!("t"), ", td.updated_at, td.assignment_id
             LIMIT ?2",
    ))?;
    let mut briefings = statement
        .query_map(
            params![
                now,
                MAX_DISPATCH_CLAIMS,
                ABANDONED_BRIEF_SECONDS,
                night_watch,
                approved[0],
                approved[1]
            ],
            task_dispatch_from_row,
        )?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);
    for briefing in &mut briefings {
        briefing.operator_rulings = resolved_rulings(transaction, &briefing.task_id.to_string())?;
        briefing.operator_wait_answer =
            operator_wait_answer(transaction, &briefing.task_id.to_string())?;
        briefing.set_aside =
            crate::set_aside::set_aside(transaction, briefing.task_id)?.map(|aside| aside.why);
        briefing.handed_on =
            crate::handed_on_work::handed_on(transaction, briefing.task_id, briefing.worker_id)?;
        briefing.starts_on_delivery =
            crate::shared_tasks::is_fresh_hand_over(transaction, briefing.task_id)?
                || crate::task_waits::is_returned_unmoved(transaction, briefing.task_id)?;
    }
    Ok(briefings)
}

/// One claimed briefing, built from the row the dispatch query returned.
///
/// Extracted so that query stays under the line limit. The destructure and the
/// struct literal are most of a function on their own, and none of it is what
/// the query is about.
fn task_dispatch_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskDispatch> {
    let priority = TaskPriority::from_str(&row.get::<_, String>(6)?)
        .map_err(|_| rusqlite::Error::InvalidQuery)?;
    Ok(TaskDispatch {
        assignment_id: row.get(0)?,
        generation: row.get(10)?,
        task_id: row
            .get::<_, String>(1)?
            .parse()
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        worker_id: row
            .get::<_, String>(2)?
            .parse()
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        session_id: row
            .get::<_, String>(3)?
            .parse()
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        title: row.get(4)?,
        description: row.get(5)?,
        priority,
        workspace: row.get(7)?,
        operator_instruction: row.get(8)?,
        // Loaded separately: a task can carry several and a scalar subquery can
        // only return one. See resolved_rulings.
        operator_rulings: Vec::new(),
        email_requester: row.get(9)?,
        jira_issue_key: row.get(11)?,
        // Loaded separately, with the rulings.
        operator_wait_answer: None,
        set_aside: None,
        handed_on: None,
        starts_on_delivery: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_age_survives_deferral_and_only_restarts_for_a_new_briefing() {
        let (store, task, _) = assigned_task();
        let initial = store.held_task_dispatches(100).unwrap().remove(0);
        assert!(!initial.queued_at_is_lower_bound);
        for now in [100, 130, 160] {
            let claim = store
                .claim_task_dispatches(now, &HashSet::new())
                .unwrap()
                .remove(0);
            assert!(
                store
                    .defer_task_dispatch(&claim.assignment_id, claim.generation, now)
                    .unwrap()
            );
            let held = store.held_task_dispatches(now).unwrap().remove(0);
            assert_eq!(held.queued_at, initial.queued_at);
            assert!(!held.queued_at_is_lower_bound);
        }
        // Distinguish generations without sleeping for a wall-clock boundary.
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_dispatches SET queue_entered_at = 1 WHERE task_id = ?1",
                [task.to_string()],
            )
            .unwrap();
        let mut connection = store.connection().unwrap();
        let tx = connection.transaction().unwrap();
        super::super::rearm_briefing_for_returned_work(&tx, task).unwrap();
        tx.commit().unwrap();
        drop(connection);
        let rearmed = store.held_task_dispatches(200).unwrap().remove(0);
        assert!(rearmed.queued_at > 1);
        assert!(!rearmed.queued_at_is_lower_bound);
    }

    #[test]
    fn queue_age_migration_preserves_lower_bounds_and_rolls_back_atomically() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE task_dispatches(assignment_id TEXT PRIMARY KEY, generation INTEGER,
             updated_at INTEGER); INSERT INTO task_dispatches VALUES ('old', 0, 123);",
            )
            .unwrap();
        {
            let tx = connection.transaction().unwrap();
            migrate_queue_age(&tx, 144).unwrap();
            tx.rollback().unwrap();
        }
        let count: i64 = connection.query_row(
            "SELECT count(*) FROM pragma_table_info('task_dispatches') WHERE name = 'queue_entered_at'",
            [], |row| row.get(0),
        ).unwrap();
        assert_eq!(count, 0);
        let tx = connection.transaction().unwrap();
        migrate_queue_age(&tx, 144).unwrap();
        tx.commit().unwrap();
        connection
            .execute("UPDATE task_dispatches SET updated_at = 999", [])
            .unwrap();
        let evidence: (i64, bool) = connection.query_row(
            "SELECT queue_entered_at, queue_age_lower_bound FROM task_dispatches WHERE assignment_id = 'old'",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(evidence, (123, true));
        let tx = connection.transaction().unwrap();
        migrate_queue_age(&tx, 144).unwrap();
        tx.commit().unwrap();
        let after: i64 = connection
            .query_row("SELECT queue_entered_at FROM task_dispatches", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(after, 123, "reopening must not reset migrated evidence");
    }

    #[test]
    fn cleared_block_returns_to_ready_with_a_new_briefing_without_preempting_work() {
        use swarm_domain::{TaskActivityActor, TaskState};
        let (store, task, session) = assigned_task();
        let old = store
            .claim_task_dispatches(100, &HashSet::new())
            .unwrap()
            .remove(0);
        store
            .complete_task_dispatch(&old.assignment_id, old.generation, 101)
            .unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        store.transition_task(task, TaskState::Blocked).unwrap();

        let current = store
            .create_task("Current work", "/workspace/petal")
            .unwrap();
        store.transition_task(current.id, TaskState::Ready).unwrap();
        store.assign_task(current.id, session).unwrap();
        store
            .transition_task(current.id, TaskState::Active)
            .unwrap();
        let upstream = store
            .create_task("Required contract", "/workspace/petal")
            .unwrap();
        store
            .add_task_prerequisite(
                task,
                upstream.id,
                "Contract first",
                &TaskActivityActor::operator(),
                102,
            )
            .unwrap();
        assert!(store.transition_task(task, TaskState::Ready).is_err());
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
        for state in [
            TaskState::Ready,
            TaskState::Active,
            TaskState::Review,
            TaskState::Completed,
        ] {
            store.transition_task(upstream.id, state).unwrap();
        }
        store.transition_task(task, TaskState::Ready).unwrap();
        assert_eq!(
            store.get_task(task).unwrap().dispatch_state,
            Some(swarm_domain::TaskDispatchState::Queued)
        );
        assert_eq!(store.get_task(current.id).unwrap().state, TaskState::Active);
        assert!(store.transition_task(task, TaskState::Active).is_err());
        let claims = store.claim_task_dispatches(103, &HashSet::new()).unwrap();
        assert!(claims.iter().all(|claim| claim.task_id != task));
        store
            .transition_task(current.id, TaskState::Review)
            .unwrap();
        let new = store
            .claim_task_dispatches(104, &HashSet::new())
            .unwrap()
            .into_iter()
            .find(|claim| claim.task_id == task)
            .expect("recovered work owes a briefing");
        assert_eq!(new.assignment_id, old.assignment_id);
        assert_eq!(new.generation, old.generation + 1);
        assert!(
            !store
                .complete_task_dispatch(&old.assignment_id, old.generation, 105)
                .unwrap()
        );
        assert!(
            store
                .complete_task_dispatch(&new.assignment_id, new.generation, 105)
                .unwrap()
        );
        store.transition_task(task, TaskState::Active).unwrap();
        assert!(
            store
                .claim_task_dispatches(106, &HashSet::new())
                .unwrap()
                .is_empty(),
            "starting recovered work must not rebrief it again"
        );
    }

    #[test]
    fn repeated_briefing_holds_are_quiet_but_completion_and_recovery_publish() {
        for recover in [false, true] {
            let (store, _, _) = assigned_task();
            crate::ready_order::rank_now(&store, 99);
            let cursor = store.list_control_room_events(0).unwrap().next_cursor;
            for now in 100..110 {
                let dispatch = store
                    .claim_task_dispatches(now, &HashSet::new())
                    .unwrap()
                    .remove(0);
                assert!(
                    store
                        .defer_task_dispatch(&dispatch.assignment_id, dispatch.generation, now)
                        .unwrap()
                );
            }
            let dispatch = store
                .claim_task_dispatches(110, &HashSet::new())
                .unwrap()
                .remove(0);
            assert!(
                store
                    .list_control_room_events(cursor)
                    .unwrap()
                    .events
                    .is_empty()
            );
            if recover {
                assert_eq!(store.recover_inflight_task_dispatches().unwrap(), 1);
                assert_eq!(store.recover_inflight_task_dispatches().unwrap(), 0);
            } else {
                assert!(
                    store
                        .complete_task_dispatch(&dispatch.assignment_id, dispatch.generation, 111)
                        .unwrap()
                );
            }
            let page = store.list_control_room_events(cursor).unwrap();
            assert_eq!(page.events.len(), 1);
            assert_eq!(page.events[0].kind, ControlRoomEventKind::TasksChanged);
        }
    }

    #[test]
    fn repaired_briefing_publishes_even_when_the_worker_is_busy() {
        let (store, _, session) = assigned_task();
        store
            .connection()
            .unwrap()
            .execute("DELETE FROM task_dispatches", [])
            .unwrap();
        crate::ready_order::rank_now(&store, 99);
        let cursor = store.list_control_room_events(0).unwrap().next_cursor;
        assert!(
            store
                .claim_task_dispatches(100, &HashSet::from([session]))
                .unwrap()
                .is_empty()
        );
        let page = store.list_control_room_events(cursor).unwrap();
        assert_eq!(page.events.len(), 1);
        assert_eq!(page.events[0].kind, ControlRoomEventKind::TasksChanged);
        assert!(
            store
                .claim_task_dispatches(101, &HashSet::from([session]))
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .list_control_room_events(page.next_cursor)
                .unwrap()
                .events
                .is_empty()
        );
    }

    #[test]
    fn returned_work_rejects_results_and_holds_from_the_prior_briefing() {
        let (store, task, session) = assigned_task();
        let old = store
            .claim_task_dispatches(100, &HashSet::new())
            .unwrap()
            .remove(0);
        store
            .transition_task(task, swarm_domain::TaskState::Active)
            .unwrap();
        store
            .transition_task(task, swarm_domain::TaskState::Review)
            .unwrap();
        store
            .transition_task(task, swarm_domain::TaskState::Active)
            .unwrap();
        let new = store
            .claim_task_dispatches(101, &HashSet::new())
            .unwrap()
            .remove(0);
        assert_eq!(old.assignment_id, new.assignment_id);
        assert_eq!(new.generation, old.generation + 1);
        assert!(
            !store
                .complete_task_dispatch(&old.assignment_id, old.generation, 102)
                .unwrap()
        );
        assert!(
            !store
                .defer_task_dispatch(&old.assignment_id, old.generation, 102)
                .unwrap()
        );
        assert!(
            !store
                .fail_task_dispatch(
                    &old.assignment_id,
                    old.generation,
                    102,
                    TaskDispatchFailure::Retryable
                )
                .unwrap()
        );
        let old_subject = format!("task-dispatch:{}:{}", old.assignment_id, old.generation);
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD,
                &old_subject,
                Some(old.worker_id),
                Some(session),
                "old",
                102,
            )
            .unwrap();
        assert!(
            store
                .standing_coordinator_refusals(10_000, 0)
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .complete_task_dispatch(&new.assignment_id, new.generation, 103)
                .unwrap()
        );
    }

    #[test]
    fn generation_migration_preserves_existing_pending_briefing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("generation.sqlite3");
        let store = TaskStore::open(&path).unwrap();
        let worker = store
            .create_worker(
                "Petal",
                swarm_domain::ProviderKind::ClaudeCode,
                "/workspace",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let task = store.create_task("Existing work", "/workspace").unwrap();
        store
            .transition_task(task.id, swarm_domain::TaskState::Ready)
            .unwrap();
        store.assign_task(task.id, session).unwrap();
        store
            .connection()
            .unwrap()
            .execute_batch(
                "DROP TRIGGER task_dispatch_queue_entered; DROP TRIGGER task_dispatch_queue_rearmed;
                 ALTER TABLE task_dispatches DROP COLUMN queue_entered_at;
                 ALTER TABLE task_dispatches DROP COLUMN queue_age_lower_bound;
                 DROP TABLE task_message_deliveries; ALTER TABLE task_returned_reviews DROP COLUMN request_message_id; ALTER TABLE task_returned_reviews DROP COLUMN request_worker_id; ALTER TABLE task_returned_reviews DROP COLUMN answer_message_id; DROP TABLE operator_submissions; DROP TABLE operator_statement_resolutions; DROP TABLE operator_statements; ALTER TABLE task_dispatches DROP COLUMN generation; PRAGMA user_version = 128;",
            )
            .unwrap();
        drop(store);
        let reopened = TaskStore::open(&path).unwrap();
        let dispatch = reopened
            .claim_task_dispatches(100, &HashSet::new())
            .unwrap()
            .remove(0);
        assert_eq!(dispatch.generation, 0);
        assert_eq!(dispatch.task_id, task.id);
        assert_eq!(
            reopened.schema_version().unwrap(),
            crate::CURRENT_SCHEMA_VERSION
        );
    }

    #[test]
    fn briefing_generation_exhaustion_rolls_back_the_task_transition() {
        let (store, task, _) = assigned_task();
        store
            .transition_task(task, swarm_domain::TaskState::Active)
            .unwrap();
        store
            .transition_task(task, swarm_domain::TaskState::Review)
            .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_dispatches SET generation = ?1 WHERE task_id = ?2",
                params![i64::MAX, task.to_string()],
            )
            .unwrap();
        assert!(
            store
                .transition_task(task, swarm_domain::TaskState::Active)
                .is_err()
        );
        assert_eq!(
            store.get_task(task).unwrap().state,
            swarm_domain::TaskState::Review
        );
    }

    #[test]
    fn assignment_scoped_refusals_cannot_replace_or_clear_a_new_assignment() {
        let (store, task, session) = assigned_task();
        let old = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap()
            .remove(0);
        let old_subject = format!("task-dispatch:{}:{}", old.assignment_id, old.generation);
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD,
                &old_subject,
                Some(old.worker_id),
                Some(session),
                "old",
                100,
            )
            .unwrap();
        store.assign_task(task, session).unwrap();
        let new = store
            .claim_task_dispatches(101, &std::collections::HashSet::new())
            .unwrap()
            .remove(0);
        assert_ne!(old.assignment_id, new.assignment_id);
        let new_subject = format!("task-dispatch:{}:{}", new.assignment_id, new.generation);
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD,
                &format!("task-brief:{task}"),
                Some(new.worker_id),
                Some(session),
                "legacy",
                101,
            )
            .unwrap();
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD_UNSENT_TEXT,
                &new_subject,
                Some(new.worker_id),
                Some(session),
                "new",
                102,
            )
            .unwrap();
        store
            .record_coordinator_refusal(
                crate::REFUSAL_DELIVERY_HELD,
                &old_subject,
                Some(old.worker_id),
                Some(session),
                "late old",
                103,
            )
            .unwrap();
        store
            .clear_coordinator_refusal(crate::REFUSAL_DELIVERY_HELD, &old_subject, 104)
            .unwrap();
        let standing = store.standing_coordinator_refusals(10_000, 0).unwrap();
        assert_eq!(standing.len(), 1);
        assert_eq!(standing[0].subject, new_subject);
        assert_eq!(standing[0].reason, "new");
    }

    #[test]
    fn prompt_hold_projection_follows_dispatch_resolution_not_retry_age() {
        for resolve_by_completion in [true, false] {
            let (store, task, session) = assigned_task();
            let delivery = store
                .claim_task_dispatches(100, &std::collections::HashSet::new())
                .unwrap()
                .remove(0);
            let subject = format!("task-brief:{task}");
            store
                .record_coordinator_refusal(
                    crate::REFUSAL_DELIVERY_HELD,
                    &subject,
                    Some(delivery.worker_id),
                    Some(WorkerSessionId::new()),
                    "obsolete session",
                    99,
                )
                .unwrap();
            assert!(
                store
                    .standing_coordinator_refusals(10_000, 0)
                    .unwrap()
                    .is_empty()
            );
            store
                .record_coordinator_refusal(
                    crate::REFUSAL_DELIVERY_HELD,
                    &subject,
                    Some(delivery.worker_id),
                    Some(session),
                    "question",
                    100,
                )
                .unwrap();
            assert_eq!(
                store
                    .standing_coordinator_refusals(10_000, 0)
                    .unwrap()
                    .len(),
                1
            );
            if resolve_by_completion {
                store
                    .complete_task_dispatch(&delivery.assignment_id, delivery.generation, 101)
                    .unwrap();
            } else {
                store
                    .transition_task(task, swarm_domain::TaskState::Active)
                    .unwrap();
                store
                    .transition_task(task, swarm_domain::TaskState::Review)
                    .unwrap();
            }
            assert!(
                store
                    .standing_coordinator_refusals(10_000, 0)
                    .unwrap()
                    .is_empty()
            );
            // A late refusal from that old delivery cannot restore the row.
            store
                .record_coordinator_refusal(
                    crate::REFUSAL_DELIVERY_HELD,
                    &subject,
                    Some(delivery.worker_id),
                    Some(session),
                    "late question",
                    10_001,
                )
                .unwrap();
            assert!(
                store
                    .standing_coordinator_refusals(10_001, 0)
                    .unwrap()
                    .is_empty()
            );
        }
    }
    use swarm_domain::{PresenceDeviceId, ProviderKind, TaskDispatchState};

    /// Queen's only non-completing exit from review used to be Active, and
    /// that transition enqueued nothing: the task changed column and the worker
    /// was never told, so it sat in Active looking like work nobody was doing.
    #[test]
    fn work_sent_back_from_review_is_briefed_again() {
        let (store, task_id, _session) = assigned_task();
        let first = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(first.len(), 1, "the original briefing");
        store
            .complete_task_dispatch(&first[0].assignment_id, first[0].generation, 100)
            .unwrap();
        store
            .transition_task(task_id, swarm_domain::TaskState::Active)
            .unwrap();
        store
            .transition_task(task_id, swarm_domain::TaskState::Review)
            .unwrap();
        assert!(
            store
                .claim_task_dispatches(100, &std::collections::HashSet::new())
                .unwrap()
                .is_empty(),
            "nothing is owed while the work sits in review"
        );

        store
            .transition_task(task_id, swarm_domain::TaskState::Active)
            .unwrap();

        let again = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(
            again.len(),
            1,
            "work handed back to a worker owes it a briefing again"
        );
        assert_eq!(again[0].task_id, task_id);
    }

    /// A worker starting its own Ready work is acting on the briefing it was
    /// just given. Re-arming there would replay it.
    #[test]
    fn a_worker_starting_its_own_ready_work_is_not_briefed_twice() {
        let (store, task_id, _session) = assigned_task();
        let first = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(first.len(), 1);
        store
            .complete_task_dispatch(&first[0].assignment_id, first[0].generation, 100)
            .unwrap();

        store
            .transition_task(task_id, swarm_domain::TaskState::Active)
            .unwrap();

        assert!(
            store
                .claim_task_dispatches(100, &std::collections::HashSet::new())
                .unwrap()
                .is_empty(),
            "starting the work is not a reason to repeat its briefing"
        );
    }

    #[test]
    fn original_and_shared_decisions_hold_delivery_until_the_gate_clears() {
        for shared in [false, true] {
            let (store, task, _) = assigned_task();
            let queen = store.ensure_queen("/workspace/queen").unwrap();
            let primary = if shared {
                store
                    .create_task("Fictional original question", "/workspace/queen")
                    .unwrap()
                    .id
            } else {
                task
            };
            let gate = swarm_domain::DecisionRequestId::new();
            let hive = store.get_task(task).unwrap().hive_id;
            store.connection().unwrap().execute(
                "INSERT INTO decision_requests(id,hive_id,requesting_worker_id,task_id,kind,urgency,title,
                 reason,risk,evidence,suggested_action,allowed_actions)
                 VALUES (?1,?2,?3,?4,'input','normal','Fictional session gate','Need a session','','','','[]')",
                params![gate.to_string(), hive.to_string(),
                    queen.id.to_string(), primary.to_string()],
            ).unwrap();
            if shared {
                let revision = store
                    .queen_task_review_evidence(task)
                    .unwrap()
                    .evidence_revision;
                store
                    .add_task_decision_link(
                        task,
                        gate,
                        "Needs the same session",
                        &revision,
                        &swarm_domain::TaskActivityActor::operator(),
                        100,
                    )
                    .unwrap();
            }
            assert!(
                store
                    .claim_task_dispatches(101, &HashSet::new())
                    .unwrap()
                    .is_empty()
            );
            let held = store.held_task_dispatches(101).unwrap();
            assert_eq!(held[0].reason, DispatchHold::OperatorDecisionPending);
            assert_eq!(
                store.get_task(task).unwrap().state,
                swarm_domain::TaskState::Ready
            );
            store
                .withdraw_decision_request(gate, queen.id, "Fictional session no longer required")
                .unwrap();
            let claims = store.claim_task_dispatches(102, &HashSet::new()).unwrap();
            assert_eq!(claims.len(), 1);
            assert_eq!(claims[0].task_id, task);
            assert!(
                claims[0].operator_rulings.is_empty(),
                "a blocker is not command permission"
            );
        }
    }

    #[test]
    fn held_briefing_prompt_evidence_is_fenced_and_read_only() {
        for invalidation in [
            "UPDATE coordinator_refusals SET cleared_at = 102",
            "UPDATE task_dispatches SET generation = generation + 1",
            "UPDATE task_assignments SET released_at = 102",
            "UPDATE worker_sessions SET ended_at = 102",
            "UPDATE coordinator_refusals SET session_id = 'different-session'",
            "UPDATE coordinator_refusals SET worker_id = NULL",
            "UPDATE coordinator_refusals SET subject = 'task-brief:legacy'",
        ] {
            let (store, _, session) = assigned_task();
            let (assignment, worker): (String, String) = store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT assignment_id, worker_id FROM task_dispatches",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            let subject = format!("task-dispatch:{assignment}:0");
            store
                .record_coordinator_refusal(
                    crate::REFUSAL_DELIVERY_HELD_UNSENT_TEXT,
                    &subject,
                    Some(WorkerId::from_str(&worker).unwrap()),
                    Some(session),
                    "private input",
                    101,
                )
                .unwrap();
            let before = store.connection().unwrap().total_changes();
            let held = store.held_task_dispatches(102).unwrap();
            assert_eq!(held[0].reason, DispatchHold::AwaitingSafeDelivery);
            assert_eq!(
                held[0].last_delivery_check.as_deref(),
                Some("delivery_held_unsent_text")
            );
            assert_eq!(store.connection().unwrap().total_changes(), before);
            store
                .connection()
                .unwrap()
                .execute(invalidation, [])
                .unwrap();
            assert!(
                store
                    .held_task_dispatches(103)
                    .unwrap()
                    .iter()
                    .all(|row| row.last_delivery_check.is_none()),
                "{invalidation}"
            );
        }
    }

    #[test]
    fn held_briefing_prompt_observation_recovers_without_changing_hold_priority() {
        let (store, _, session) = assigned_task();
        let (assignment, worker): (String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT assignment_id, worker_id FROM task_dispatches",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let subject = format!("task-dispatch:{assignment}:0");
        for (kind, now) in [
            (crate::REFUSAL_DELIVERY_HELD_UNSENT_TEXT, 101),
            (crate::REFUSAL_DELIVERY_HELD, 102),
        ] {
            store
                .record_coordinator_refusal(
                    kind,
                    &subject,
                    Some(WorkerId::from_str(&worker).unwrap()),
                    Some(session),
                    "observation",
                    now,
                )
                .unwrap();
            assert_eq!(
                store.held_task_dispatches(now).unwrap()[0]
                    .last_delivery_check
                    .as_deref(),
                Some(kind)
            );
        }
        store
            .renew_worker_engagement(
                session,
                Some(swarm_domain::PresenceDeviceId::new()),
                103,
                300,
            )
            .unwrap();
        assert_eq!(
            store.held_task_dispatches(104).unwrap()[0].reason,
            DispatchHold::OperatorInTheTerminal
        );
        store
            .clear_coordinator_refusal(crate::REFUSAL_DELIVERY_HELD, &subject, 105)
            .unwrap();
        assert!(
            store.held_task_dispatches(106).unwrap()[0]
                .last_delivery_check
                .is_none()
        );
    }

    fn assigned_task() -> (TaskStore, TaskId, WorkerSessionId) {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/workspace/queen").unwrap();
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
            .create_task_with_details(
                "Polish the empty state",
                "Keep the bee expressive at mobile size.",
                TaskPriority::High,
                "/workspace/petal",
            )
            .unwrap();
        store
            .transition_task(task.id, swarm_domain::TaskState::Ready)
            .unwrap();
        store.assign_task(task.id, session).unwrap();
        (store, task.id, session)
    }

    #[test]
    fn fresh_successor_never_replays_delivered_or_uncertain_briefings() {
        use swarm_domain::{
            ConversationRecovery, ConversationRecoveryEvidence, ConversationRecoveryState,
        };
        for delivered in [true, false] {
            let (store, task_id, previous) = assigned_task();
            let dispatch = store
                .claim_task_dispatches(100, &HashSet::new())
                .unwrap()
                .remove(0);
            if delivered {
                assert!(
                    store
                        .complete_task_dispatch(&dispatch.assignment_id, dispatch.generation, 101)
                        .unwrap()
                );
            } else {
                assert_eq!(store.recover_inflight_task_dispatches().unwrap(), 1);
            }
            let before = store.get_task(task_id).unwrap().dispatch_state;
            let mut recovery = ConversationRecovery::new(None, true);
            let ConversationRecoveryState::Attempt {
                attempt: continuation,
            } = recovery.state()
            else {
                panic!("continue");
            };
            recovery.observe(
                continuation,
                ConversationRecoveryEvidence::ContextUnavailable,
            );
            let ConversationRecoveryState::Attempt { attempt: fresh } = recovery.state() else {
                panic!("fresh");
            };
            let successor = WorkerSessionId::new();
            assert!(
                store
                    .reconcile_continuation_successor(previous, continuation, successor, fresh)
                    .unwrap()
            );
            // Exercise normal assignment repair and rebrief selection, not just
            // the handoff's immediate database contents.
            for now in [102, 200] {
                assert!(
                    store
                        .claim_task_dispatches(now, &HashSet::new())
                        .unwrap()
                        .is_empty()
                );
            }
            assert_eq!(store.get_task(task_id).unwrap().dispatch_state, before);
        }
    }

    #[test]
    fn night_watch_holds_experimental_briefs_without_spending_attempts() {
        for provider in ["gemini", "grok", "opencode", "future-provider"] {
            let (store, task_id, session) = assigned_task();
            store.connection().unwrap().execute(
                "UPDATE worker_profiles SET provider = ?1 WHERE id = (SELECT assigned_worker_id FROM tasks WHERE id = ?2)",
                params![provider, task_id.to_string()],
            ).unwrap();
            store
                .set_manual_presence(Some(swarm_domain::PresenceMode::NightWatch), 100)
                .unwrap();
            for now in 100..105 {
                assert!(
                    store
                        .claim_task_dispatches(now, &HashSet::new())
                        .unwrap()
                        .is_empty()
                );
            }
            let held = store.held_task_dispatches(105).unwrap();
            assert_eq!(held.len(), 1);
            assert_eq!(held[0].reason, DispatchHold::ExperimentalDuringNightWatch);
            let attempts: i64 = store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT attempts FROM task_dispatches WHERE task_id = ?1",
                    [task_id.to_string()],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(attempts, 0);
            store
                .set_manual_presence(Some(swarm_domain::PresenceMode::AtHive), 106)
                .unwrap();
            let resumed = store.claim_task_dispatches(106, &HashSet::new()).unwrap();
            assert_eq!(resumed.len(), 1);
            assert_eq!(resumed[0].session_id, session);
            assert_eq!(resumed[0].task_id, task_id);
        }
    }

    #[test]
    fn assignment_waits_for_engagement_then_delivers_to_current_session() {
        let (store, task_id, session) = assigned_task();
        assert_eq!(
            store.get_task(task_id).unwrap().dispatch_state,
            Some(TaskDispatchState::Queued)
        );
        store
            .renew_worker_engagement(session, Some(PresenceDeviceId::new()), 100, 300)
            .unwrap();
        assert!(
            store
                .claim_task_dispatches(101, &std::collections::HashSet::new())
                .unwrap()
                .is_empty()
        );

        let dispatches = store
            .claim_task_dispatches(401, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(dispatches.len(), 1);
        assert_eq!(dispatches[0].task_id, task_id);
        assert_eq!(dispatches[0].session_id, session);
        assert_eq!(dispatches[0].priority, TaskPriority::High);
        assert_eq!(
            store.get_task(task_id).unwrap().dispatch_state,
            Some(TaskDispatchState::Dispatching)
        );

        assert!(
            store
                .complete_task_dispatch(&dispatches[0].assignment_id, dispatches[0].generation, 402)
                .unwrap()
        );
        assert_eq!(
            store.get_task(task_id).unwrap().dispatch_state,
            Some(TaskDispatchState::Delivered)
        );
    }

    #[test]
    fn draft_assignment_records_ownership_without_briefing() {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/workspace/queen").unwrap();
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
            .create_task("Shape the task", "/workspace/petal")
            .unwrap();

        let assigned = store.assign_task(task.id, session).unwrap();

        assert_eq!(assigned.state, swarm_domain::TaskState::Draft);
        assert_eq!(assigned.assigned_worker_id, Some(worker.id));
        assert_eq!(assigned.dispatch_state, None);
        assert!(
            store
                .claim_task_dispatches(100, &std::collections::HashSet::new())
                .unwrap()
                .is_empty()
        );

        let ready = store
            .transition_task(task.id, swarm_domain::TaskState::Ready)
            .unwrap();
        assert_eq!(ready.dispatch_state, Some(TaskDispatchState::Queued));
        assert_eq!(
            store
                .claim_task_dispatches(101, &std::collections::HashSet::new())
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn one_worker_receives_only_the_first_ready_brief_until_it_finishes() {
        let (store, first_id, session) = assigned_task();
        let second = store
            .create_task("Second queued task", "/workspace/petal")
            .unwrap();
        store
            .transition_task(second.id, swarm_domain::TaskState::Ready)
            .unwrap();
        store.assign_task(second.id, session).unwrap();

        let holds = store.held_task_dispatches(100).unwrap();
        let second_hold = holds
            .iter()
            .find(|hold| hold.task_id == second.id.to_string())
            .unwrap();
        assert_eq!(second_hold.reason, DispatchHold::WaitingItsTurn);
        assert_eq!(second_hold.blocking_task_id, Some(first_id.to_string()));

        let first_dispatch = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(first_dispatch.len(), 1);
        assert_eq!(first_dispatch[0].task_id, first_id);
        let worker_id = first_dispatch[0].worker_id;
        store
            .complete_task_dispatch(
                &first_dispatch[0].assignment_id,
                first_dispatch[0].generation,
                101,
            )
            .unwrap();
        assert!(
            store
                .claim_task_dispatches(102, &std::collections::HashSet::new())
                .unwrap()
                .is_empty()
        );

        store
            .transition_task(first_id, swarm_domain::TaskState::Active)
            .unwrap();
        assert!(
            store
                .claim_task_dispatches(103, &std::collections::HashSet::new())
                .unwrap()
                .is_empty()
        );
        store
            .transition_task(first_id, swarm_domain::TaskState::Review)
            .unwrap();
        store
            .transition_task(first_id, swarm_domain::TaskState::Completed)
            .unwrap();

        let next_dispatch = store
            .claim_task_dispatches(104, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(next_dispatch.len(), 1);
        assert_eq!(next_dispatch[0].task_id, second.id);
        assert_eq!(next_dispatch[0].worker_id, worker_id);
    }

    #[test]
    fn an_unconfirmed_briefing_is_forgotten_once_its_work_moves_on() {
        // Observed 2026-08-20: six unconfirmed briefings, the oldest eight days
        // old, against tasks that had been completed, blocked, or sent to
        // review. One belonged to a worker with no open work at all. The mark
        // says "Swarm could not confirm this landed", which is a question about
        // work still waiting to be done — once the task has moved on it is
        // answered or moot, and nothing was clearing it.
        let (store, task_id, _session) = assigned_task();
        let claimed = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap();
        store
            .fail_task_dispatch(
                &claimed[0].assignment_id,
                claimed[0].generation,
                101,
                TaskDispatchFailure::Uncertain,
            )
            .unwrap();
        assert_eq!(store.workers_with_unconfirmed_delivery().unwrap().len(), 1);

        // Still waiting to be done: the question stands.
        assert_eq!(store.forget_moot_unconfirmed_briefings().unwrap(), 0);
        assert_eq!(store.workers_with_unconfirmed_delivery().unwrap().len(), 1);

        for state in [
            swarm_domain::TaskState::Active,
            swarm_domain::TaskState::Review,
            swarm_domain::TaskState::Completed,
        ] {
            store.transition_task(task_id, state).unwrap();
        }

        assert_eq!(store.forget_moot_unconfirmed_briefings().unwrap(), 1);
        assert!(
            store
                .workers_with_unconfirmed_delivery()
                .unwrap()
                .is_empty(),
            "a briefing about finished work stops marking the worker"
        );
    }

    #[test]
    fn a_briefing_survives_its_task_being_started_before_delivery() {
        // Observed 2026-08-20: an imported email task was assigned at 00:32:29
        // and started at 00:32:50 — twenty-one seconds later, inside the
        // thirty-second delivery interval. Requiring 'ready' at claim time
        // meant the briefing was never claimed, never attempted, and reported
        // no error, while the woken worker sat at a blank prompt.
        let (store, task_id, _session) = assigned_task();

        store
            .transition_task(task_id, swarm_domain::TaskState::Active)
            .unwrap();

        let claimed = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap();

        assert_eq!(
            claimed.len(),
            1,
            "work already started is still owed its briefing"
        );
        assert_eq!(claimed[0].task_id, task_id);
    }

    #[test]
    fn other_active_work_still_holds_a_briefing_back() {
        // The task being briefed does not count against itself, but a
        // different active task does: that is the rule that stops a worker
        // being handed new work while it is busy.
        let (store, first_id, session) = assigned_task();
        let second = store
            .create_task("Second queued task", "/workspace/petal")
            .unwrap();
        store
            .transition_task(second.id, swarm_domain::TaskState::Ready)
            .unwrap();
        store.assign_task(second.id, session).unwrap();
        let first = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap();
        store
            .complete_task_dispatch(&first[0].assignment_id, first[0].generation, 101)
            .unwrap();

        store
            .transition_task(first_id, swarm_domain::TaskState::Active)
            .unwrap();

        assert!(
            store
                .claim_task_dispatches(102, &std::collections::HashSet::new())
                .unwrap()
                .is_empty(),
            "the second task waits while the first is under way"
        );
    }

    #[test]
    fn reassignment_and_session_release_cancel_only_queued_briefings() {
        let (store, task_id, first_session) = assigned_task();
        let second = store
            .create_worker(
                "Violet",
                ProviderKind::ClaudeCode,
                "/workspace/violet",
                false,
                2,
            )
            .unwrap();
        let second_session = WorkerSessionId::new();
        store
            .bind_worker_session(second.id, second_session)
            .unwrap();

        store.assign_task(task_id, second_session).unwrap();
        let dispatches = store
            .claim_task_dispatches(100, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(dispatches.len(), 1);
        assert_eq!(dispatches[0].session_id, second_session);
        assert_ne!(dispatches[0].session_id, first_session);

        let second_task = store
            .create_task_with_details(
                "Verify mobile controls",
                "",
                TaskPriority::Normal,
                "/workspace/violet",
            )
            .unwrap();
        store.assign_task(second_task.id, second_session).unwrap();
        assert_eq!(
            store.release_session_assignments(second_session).unwrap(),
            2
        );
        assert!(
            store
                .claim_task_dispatches(101, &std::collections::HashSet::new())
                .unwrap()
                .is_empty()
        );
        assert_eq!(store.get_task(second_task.id).unwrap().dispatch_state, None);
    }

    #[test]
    fn crash_ambiguity_never_replays_a_task_briefing() {
        let (store, task_id, _) = assigned_task();
        assert_eq!(
            store
                .claim_task_dispatches(100, &std::collections::HashSet::new())
                .unwrap()
                .len(),
            1
        );
        assert_eq!(store.recover_inflight_task_dispatches().unwrap(), 1);
        assert!(
            store
                .claim_task_dispatches(101, &std::collections::HashSet::new())
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store.get_task(task_id).unwrap().dispatch_state,
            Some(TaskDispatchState::Uncertain)
        );
    }

    /// Thirteen briefings sat six hours with `attempts` at zero and nothing
    /// anywhere saying why: a dispatch the claim skips is never attempted, so
    /// it never reaches the refusal ledger either. From the board it looked
    /// like Queen had assigned work and nothing had happened.
    #[test]
    fn a_briefing_that_is_not_moving_says_what_it_is_waiting_on() {
        use swarm_domain::{TaskActivityActor, TaskPriority, TaskState};
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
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
            .create_task_with_details("Brief me", "", TaskPriority::Normal, "/workspace/petal")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::worker(queen.id))
            .unwrap();

        // Nothing in the way: it is simply next.
        let waiting = store.held_task_dispatches(1_000).unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].reason, DispatchHold::AwaitingSafeDelivery);
        assert_eq!(waiting[0].blocking_task_id, None);
        assert_eq!(waiting[0].worker_name, "Petal");

        // The operator opens that terminal. The briefing is now held, and says so.
        let device = swarm_domain::PresenceDeviceId::new();
        store
            .renew_worker_engagement(session, Some(device), 1_000, 300)
            .unwrap();

        let held = store.held_task_dispatches(1_100).unwrap();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].reason, DispatchHold::OperatorInTheTerminal);
        assert_eq!(held[0].task_id, task.id.to_string());
    }

    /// The other legitimate hold: one worker, one task at a time.
    #[test]
    fn a_worker_already_working_is_a_different_answer_from_an_open_terminal() {
        use swarm_domain::{TaskActivityActor, TaskPriority, TaskState};
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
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

        let busy = store
            .create_task_with_details("Under way", "", TaskPriority::Normal, "/workspace/petal")
            .unwrap();
        store.transition_task(busy.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(busy.id, worker.id, &TaskActivityActor::worker(queen.id))
            .unwrap();
        store.transition_task(busy.id, TaskState::Active).unwrap();

        let next = store
            .create_task_with_details("Waiting", "", TaskPriority::Normal, "/workspace/petal")
            .unwrap();
        store.transition_task(next.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(next.id, worker.id, &TaskActivityActor::worker(queen.id))
            .unwrap();

        let held = store.held_task_dispatches(1_000).unwrap();
        let waiting = held
            .iter()
            .find(|entry| entry.task_id == next.id.to_string())
            .expect("the second briefing is queued");
        assert_eq!(waiting.reason, DispatchHold::WorkerAlreadyWorking);
        assert_eq!(waiting.blocked_by.as_deref(), Some("Under way"));
        assert_eq!(waiting.blocking_task_id, Some(busy.id.to_string()));
        assert_eq!(waiting.at_prompt, None);

        // A worker stopped at a prompt reads as working. It is not (ADR 0272).
        let tool = Some("Artifact (read)".to_owned());
        store
            .sync_permission_prompts(
                &[crate::SeenPrompt {
                    worker_id: worker.id,
                    tool: tool.clone(),
                    no_at: None,
                }],
                &[],
                900,
            )
            .unwrap();
        let stopped = store.held_task_dispatches(1_000).unwrap();
        assert_eq!(stopped.len(), held.len());
        assert_eq!(
            stopped[0].at_prompt,
            Some(crate::PermissionPrompt {
                tool,
                since: 900,
                no_at: None,
            })
        );
        store
            .sync_permission_prompts(&[], &[worker.id], 950)
            .unwrap();

        // Engagement takes precedence; do not attribute that hold to a task.
        store
            .renew_worker_engagement(
                session,
                Some(swarm_domain::PresenceDeviceId::new()),
                1_000,
                300,
            )
            .unwrap();
        let held = store.held_task_dispatches(1_100).unwrap();
        let waiting = held
            .iter()
            .find(|entry| entry.task_id == next.id.to_string())
            .unwrap();
        assert_eq!(waiting.reason, DispatchHold::OperatorInTheTerminal);
        assert_eq!(waiting.blocked_by, None);
        assert_eq!(waiting.blocking_task_id, None);

        // Once current work leaves Active, it is not a blocker merely because
        // it remains assigned to the same worker.
        store.transition_task(busy.id, TaskState::Review).unwrap();
        let held = store.held_task_dispatches(1_400).unwrap();
        let waiting = held
            .iter()
            .find(|entry| entry.task_id == next.id.to_string())
            .unwrap();
        assert_eq!(waiting.reason, DispatchHold::AwaitingSafeDelivery);
        assert_eq!(waiting.blocking_task_id, None);
    }

    /// An engaged worker with a live session and no work briefed yet.
    fn engaged_worker() -> (TaskStore, WorkerSessionId) {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/workspace/queen").unwrap();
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
        store
            .renew_worker_engagement(session, Some(PresenceDeviceId::new()), 100, 300)
            .unwrap();
        (store, session)
    }

    /// A briefing is not typed into a worker that is MID-TURN.
    ///
    /// The operator watched this happen: "the queen will insert comments into a
    /// working/active/buzzing worker instead of queueing them which has caused a
    /// worker to get off track." D365 Solutions left the Customer Insights job
    /// they were steering, for a task that was sitting BLOCKED — so the
    /// interruption traded live operator work for work going nowhere.
    ///
    /// A briefing is TYPED INTO A LIVE TERMINAL, so arriving mid-turn it does not
    /// queue, it interrupts. The two guards that existed — an operator engagement
    /// and other active work — are both about what the BOARD says, and neither
    /// asks whether the agent is currently thinking.
    ///
    /// The unclaimed briefing stays queued and is offered again next pass. That
    /// matters: skipping after claiming would burn an attempt on a delivery that
    /// never happened.
    #[test]
    fn a_briefing_is_not_claimed_for_a_worker_that_is_mid_turn() {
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
        ready_task_assigned_to(&store, session, "Carry something");

        let mid_turn = std::collections::HashSet::from([session]);
        assert!(
            store
                .claim_task_dispatches(1_000, &mid_turn)
                .unwrap()
                .is_empty(),
            "nothing is typed into a worker that is thinking"
        );

        // And it was HELD, not spent: the same briefing is still claimable once
        // the turn ends.
        let claimed = store
            .claim_task_dispatches(1_000, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(
            claimed.len(),
            1,
            "the briefing waited rather than being lost"
        );
        assert_eq!(claimed[0].worker_id, worker.id);
    }

    fn ready_task_assigned_to(store: &TaskStore, session: WorkerSessionId, title: &str) -> TaskId {
        let task = store
            .create_task_with_details(title, "", TaskPriority::Normal, "/workspace/petal")
            .unwrap();
        store
            .transition_task(task.id, swarm_domain::TaskState::Ready)
            .unwrap();
        store.assign_task(task.id, session).unwrap();
        task.id
    }

    /// The shape behind "workers are idle and she hasn't pushed them to work".
    ///
    /// Ready work that reached Ready through neither path that creates a
    /// briefing has none, so it can never be delivered — and because queue
    /// order was decided on task position alone, it also held up every later
    /// task for that worker. Measured 2026-08-24: sixteen briefings queued and
    /// zero claimable.
    #[test]
    fn missing_briefing_repair_respects_capacity_and_resumes_when_space_opens() {
        let (store, _, session) = assigned_task();
        store
            .connection()
            .unwrap()
            .execute("DELETE FROM task_dispatches", [])
            .unwrap();
        for index in 0..MAX_PENDING_DISPATCHES {
            let task = store
                .create_task(&format!("Repair {index}"), "/workspace/petal")
                .unwrap();
            store
                .transition_task(task.id, swarm_domain::TaskState::Ready)
                .unwrap();
            store.assign_task(task.id, session).unwrap();
            store
                .connection()
                .unwrap()
                .execute("DELETE FROM task_dispatches", [])
                .unwrap();
        }
        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        assert_eq!(
            TaskStore::rebrief_ready_work_without_a_briefing(&transaction).unwrap(),
            usize::try_from(MAX_PENDING_DISPATCHES).unwrap()
        );
        assert_eq!(
            TaskStore::rebrief_ready_work_without_a_briefing(&transaction).unwrap(),
            0
        );
        let missing: i64 = transaction
            .query_row(
                "SELECT COUNT(*) FROM task_assignments a WHERE NOT EXISTS
             (SELECT 1 FROM task_dispatches d WHERE d.assignment_id = a.id)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(missing, 1, "unadmitted work remains discoverable");
        transaction
            .execute(
            "UPDATE task_dispatches SET state = 'delivered', delivered_at = 100 WHERE assignment_id =
             (SELECT assignment_id FROM task_dispatches ORDER BY task_id LIMIT 1)",
                [],
            )
            .unwrap();
        assert_eq!(
            TaskStore::rebrief_ready_work_without_a_briefing(&transaction).unwrap(),
            1
        );
        let pending: i64 = transaction
            .query_row(
                "SELECT COUNT(*) FROM task_dispatches WHERE state IN ('queued','dispatching')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, MAX_PENDING_DISPATCHES);
        transaction.commit().unwrap();
    }

    #[test]
    fn ready_work_that_was_never_briefed_is_briefed_rather_than_stranded() {
        let (store, session) = engaged_worker();
        let task_id = ready_task_assigned_to(&store, session, "Never briefed");
        // Reaching Ready by a path that leaves no dispatch row behind.
        store
            .connection()
            .unwrap()
            .execute("DELETE FROM task_dispatches", [])
            .unwrap();

        let claimed = store
            .claim_task_dispatches(401, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(
            claimed
                .iter()
                .filter(|dispatch| dispatch.task_id == task_id)
                .count(),
            1,
            "assigned Ready work with no briefing must be given one"
        );
    }

    /// Sculpt Studio's stall.
    ///
    /// A briefing that was delivered and never started leaves its task Ready
    /// forever. Holding the queue on position with no time limit let that one
    /// task block every later task for its worker indefinitely. Once the
    /// briefing is old enough that the worker plainly is not acting on it, the
    /// queue moves on; whether to chase the abandoned one is Queen's to judge,
    /// not the queue's.
    #[test]
    fn work_already_briefed_does_not_hold_up_the_rest_of_the_queue() {
        let (store, session) = engaged_worker();
        let stalled = ready_task_assigned_to(&store, session, "Briefed, never started");
        let delivered = store
            .claim_task_dispatches(401, &std::collections::HashSet::new())
            .unwrap();
        assert_eq!(delivered.len(), 1);
        store
            .complete_task_dispatch(&delivered[0].assignment_id, delivered[0].generation, 402)
            .unwrap();

        let behind = ready_task_assigned_to(&store, session, "Behind it");

        // Still being acted on: the queue holds, which is the rule that keeps a
        // worker from being handed two tasks at once.
        assert!(
            store
                .claim_task_dispatches(403, &std::collections::HashSet::new())
                .unwrap()
                .is_empty(),
            "a briefing delivered seconds ago must still hold the queue"
        );

        // An hour later it plainly is not being acted on. Written out rather
        // than derived from the constant, so the contract is asserted and not
        // just restated.
        let an_hour_later = 402 + 60 * 60;
        let claimed = store
            .claim_task_dispatches(an_hour_later, &std::collections::HashSet::new())
            .unwrap();
        assert!(
            claimed.iter().any(|dispatch| dispatch.task_id == behind),
            "an abandoned briefing must not block the queue forever"
        );
        assert!(
            !claimed.iter().any(|dispatch| dispatch.task_id == stalled),
            "and it must not be briefed a second time on every tick"
        );
    }
}
