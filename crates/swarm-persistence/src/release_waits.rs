//! Merged work that waits for its release (ADR 0180).
//!
//! A task in Awaiting Release names no person: its next move belongs to "the
//! release", an event. So nothing told anyone when merged work had waited too
//! long, and the work queued behind it waited too.
//!
//! Three parts, kept apart on purpose:
//!
//! - **What git says.** The API reads each stay's merge from its workspace's
//!   own refs and records it here. Persistence never runs git.
//! - **When it is too long.** The rules live in `swarm_domain::release_waits`.
//! - **What it raises.** One attention row per workspace for Queen, on the
//!   task that has waited longest, and one reminder from Swarm to whoever
//!   releases it, once per stay. The operator is never told by this: Queen
//!   decides that (ADR 0061, ADR 0082).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::str::FromStr;

use rusqlite::params;
use swarm_domain::{
    ReleaseWaitTrigger, TaskId, UNMEASURED_TAIL_SECONDS, WorkerId, WorkerSessionId,
    release_wait_duration, release_wait_slow_tail_seconds, release_wait_started_at,
    release_wait_trigger,
};
use uuid::Uuid;

use crate::messages::MessageEnd;
use crate::spare_workers::{main_of, spare};
use crate::{TaskStore, TaskStoreError};

/// Whether the merged-work row aliased `$row` still says something true about
/// the task aliased `$task`, its own (ADR 0180). The release clears it, by
/// moving the task on. So does a card filed for the operator, who then has it
/// in Needs you (ADR 0181), Swarm's release card for its repository (ADR
/// 0205), and production found carrying its merge (ADR 0216). And so does
/// Queen's record of the task its release waits for (ADR 0280).
///
/// ⚠️ SO DOES THE OPERATOR'S ANSWER (ADR 0278). The wait starts again there,
/// and a card that names the task among others moves nothing on the task
/// itself, so the revision the row was raised for still stood. On 2026-12-12
/// one row outlived three answers of "Release it" and was asked of Queen in 85
/// of her 92 finishes.
///
/// Read by what wakes Queen, by whose the task is, and by the pass that raises
/// the next row, so the three cannot disagree.
macro_rules! merged_row_stands {
    ($row:literal, $task:literal) => {
        concat!(
            "(",
            $row,
            ".kind = 'merged_work_waiting_attention'
              AND ",
            $row,
            ".state = 'completed'
              AND ",
            $row,
            ".evidence_revision = ",
            $task,
            ".updated_at
              AND ",
            $task,
            ".state = 'awaiting_release' AND ",
            $task,
            ".removed_at IS NULL
              AND COALESCE(",
            $row,
            ".finished_at, ",
            $row,
            ".created_at) >= ",
            $crate::release_waits::release_wait_since!($task),
            "
              AND NOT ",
            $crate::release_waits::operator_holds_release!($task),
            "
              AND NOT ",
            $crate::release_cards::release_card_holds_workspace!($task),
            "
              AND NOT ",
            $crate::release_holds::release_is_held!($task),
            "
              AND NOT EXISTS(SELECT 1 FROM release_waits served
                             WHERE served.task_id = ",
            $task,
            ".id
                               AND served.left_at IS NULL
                               AND served.served_by IS NOT NULL))"
        )
    };
}
pub(crate) use merged_row_stands;

/// Whether the Awaiting Release task aliased `$task` is Queen's to move, read
/// at `$now` (ADR 0246). It is when it has waited longest of its workspace's
/// stays and that wait has passed a day, counted from its park or from the
/// operator's latest answer to a card on it, whichever is later.
///
/// The merged-work row above needs git to show the merge. On 2026-12-11 git
/// showed it for 10 of 92 stays, because squash merges carry none of a task's
/// recorded commits, so 82 stays could never reach anyone, some for 93 hours.
/// This reads no git. Its day is `UNMEASURED_TAIL_SECONDS`, the Hive's
/// measured slow tail.
///
/// A pending card that waits on the operator holds it, as it holds the
/// merged-work row (ADR 0181): the operator already has it in Needs you. Only
/// the head counts, so a workspace's pile is one task on her list.
///
/// A stay Queen holds herself (`queen_holds_release!`) stays hers, and the
/// head is read past it (ADR 0251). On 2026-12-11 every head she owned was one
/// she held, and the 51 stays behind one of them named nobody.
///
/// Work that production already carries is hers at once, held or not (ADR
/// 0266): no release is coming, so what is left has to be named, and a hold
/// only wrote the same reason on it again. The head is read past it too.
///
/// So is merged work from the moment Swarm raises it to her (ADR 0278). Its row
/// put the task on her list while the task still named the release, and a hold
/// is accepted only on work that names her, so nothing she could record
/// accounted for it until the day had passed.
///
/// Work whose release waits for a task she named is not hers, and never the
/// head (ADR 0280): that task has limits of its own, and the wait starts again
/// when it is done.
///
/// ⚠️ FOUR HOURS, NOT A DAY, WHEN WHOEVER RELEASES IT HAS NOTHING ACTIVE (ADR
/// 0300). Measured, not chosen: of the 1,418 stays that ended in the 30 days
/// to 2026-12-16, half ended within 2.5 hours and 59% within four. Past that,
/// a releaser working on nothing is not about to ship it, and nobody tells
/// them to: on 2026-12-15 four public-website stays waited three hours past
/// the swap they rode on while their worker rested. A releaser busy with
/// other work keeps the day.
///
/// The task projection reads this for the next move's owner, and Queen's wake
/// reads it for her list, so the two cannot disagree.
macro_rules! awaiting_release_for_queen {
    ($task:literal, $now:literal) => {
        concat!(
            "(",
            $task,
            ".state = 'awaiting_release'
              AND NOT ",
            $crate::release_waits::operator_holds_release!($task),
            "
              AND (",
            $crate::steps_left::production_carries!($task),
            "
                OR EXISTS(SELECT 1 FROM coordinator_actions merged_row
                          WHERE merged_row.task_id = ",
            $task,
            ".id AND ",
            $crate::release_waits::merged_row_stands!("merged_row", $task),
            ")
                OR ",
            $crate::release_waits::release_wait_since!($task),
            " <= ",
            $now,
            " - 14400
              AND (",
            $crate::release_waits::release_wait_since!($task),
            " <= ",
            $now,
            " - 86400
                OR ",
            $crate::release_waits::releaser_has_nothing_active!($task),
            ")
              AND NOT ",
            $crate::release_holds::release_is_held!($task),
            "
              AND (",
            $crate::release_waits::queen_holds_release!($task),
            "
                OR ",
            $task,
            ".id IS (SELECT head.id FROM tasks head
                  WHERE head.workspace = ",
            $task,
            ".workspace
                    AND head.state = 'awaiting_release' AND head.removed_at IS NULL
                    AND NOT ",
            $crate::release_waits::operator_holds_release!("head"),
            "
                    AND NOT ",
            $crate::release_waits::queen_holds_release!("head"),
            "
                    AND NOT ",
            $crate::steps_left::production_carries!("head"),
            "
                    AND NOT ",
            $crate::release_holds::release_is_held!("head"),
            "
                  ORDER BY ",
            $crate::release_waits::release_wait_since!("head"),
            ", head.id
                  LIMIT 1))))"
        )
    };
}
pub(crate) use awaiting_release_for_queen;

/// Whether whoever releases the Awaiting Release task aliased `$task` has no
/// Active task (ADR 0300): the worker Queen named, else its assignee, with a
/// spare worker's repository's main worker in its place, as Swarm's reminder
/// picks them (ADR 0252). Whether a session is resting is not stored, so
/// nothing Active is the board's own word for a worker free to release. A
/// task nobody releases has nobody working towards its release either.
macro_rules! releaser_has_nothing_active {
    ($task:literal) => {
        concat!(
            "NOT EXISTS(SELECT 1 FROM tasks busy
                WHERE busy.state = 'active' AND busy.removed_at IS NULL
                  AND busy.assigned_worker_id = ",
            $crate::release_waits::releaser_of!($task),
            ")"
        )
    };
}
pub(crate) use releaser_has_nothing_active;

/// Who releases the Awaiting Release task aliased `$task`, as Swarm's reminder
/// picks them (ADR 0252): the worker Queen named, else its assignee, with a
/// spare worker's repository's main worker in its place. NULL for a task
/// nobody releases.
macro_rules! releaser_of {
    ($task:literal) => {
        concat!(
            "(SELECT CASE WHEN ",
            $crate::spare_workers::spare!("chosen"),
            " THEN ",
            $crate::spare_workers::main_of!("chosen"),
            " ELSE chosen.id END
              FROM worker_profiles chosen
              WHERE chosen.id = COALESCE(
                  (SELECT named.worker_id FROM task_releasers named
                   JOIN worker_profiles named_worker
                     ON named_worker.id = named.worker_id
                    AND named_worker.archived_at IS NULL
                   WHERE named.task_id = ",
            $task,
            ".id), ",
            $task,
            ".assigned_worker_id))"
        )
    };
}
pub(crate) use releaser_of;

/// Whether Queen holds the task aliased `$task` herself: her review receipt on
/// it, an operator deferral or an external condition, recorded in the state it
/// is in now (ADR 0251). The receipts that settle her review
/// (`queen_review_settled_waits`), read without their repeat count, because
/// the first hold she records is already a hold. A state change ends it, so
/// a stay parked again is not held by a receipt from before.
macro_rules! queen_holds_release {
    ($task:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM queen_task_review_receipts queen_hold
                    WHERE queen_hold.task_id = ",
            $task,
            ".id
                      AND queen_hold.kind IN ('operator_deferral', 'external_condition')
                      AND NOT EXISTS(SELECT 1 FROM task_activity hold_moved
                          WHERE hold_moved.task_id = ",
            $task,
            ".id AND hold_moved.kind = 'state_changed'
                            AND hold_moved.sequence > queen_hold.recorded_sequence))"
        )
    };
}
pub(crate) use queen_holds_release;

/// When the Awaiting Release task aliased `$task` began to wait: its last
/// park, or a later answer to a card on it, read as `wait_restarted_during_stay`
/// reads one (ADR 0181, ADR 0230). The operator's answer or a withdrawal
/// starts the clock again; Queen's grant does not. The end of a hold on its
/// release does too (ADR 0280).
macro_rules! release_wait_since {
    ($task:literal) => {
        concat!(
            "max(COALESCE((SELECT max(parked.occurred_at) FROM task_activity parked
                     WHERE parked.task_id = ",
            $task,
            ".id
                       AND parked.to_state = 'awaiting_release'
                       AND parked.kind = 'state_changed'), ",
            $task,
            ".updated_at),
                 COALESCE((SELECT max(COALESCE(answered.resolved_at, answered.withdrawn_at))
                     FROM decision_requests answered
                     WHERE (answered.id IN (SELECT decision_id FROM task_decision_membership
                                            WHERE task_id = ",
            $task,
            ".id)
                            OR (answered.state = 'resolved'
                                AND answered.id IN (SELECT named.decision_id
                                    FROM release_wait_card_tasks named
                                    WHERE named.task_id = ",
            $task,
            ".id)))
                       AND ((answered.state = 'resolved' AND answered.granted_by_queen IS NULL)
                            OR answered.state = 'withdrawn')), 0),
                 COALESCE(",
            $crate::release_holds::release_hold_ended!($task),
            ", 0))"
        )
    };
}
pub(crate) use release_wait_since;

/// Whether every pending card linked to the task aliased `$task` waits on the
/// operator: one is pending and none of them is Queen's to grant (ADR 0181).
/// One definition, read by the pass that raises a stall row and by the rule
/// that keeps one live, so filing a card clears a row already raised.
macro_rules! operator_holds_release {
    ($task:literal) => {
        concat!(
            "(EXISTS(SELECT 1 FROM decision_requests held_card
                     WHERE held_card.id IN (SELECT decision_id FROM task_decision_membership
                                            WHERE task_id = ",
            $task,
            ".id)
                       AND held_card.state = 'pending')
              AND NOT EXISTS(SELECT 1 FROM decision_requests d
                     WHERE d.id IN (SELECT decision_id FROM task_decision_membership
                                    WHERE task_id = ",
            $task,
            ".id)
                       AND d.state = 'pending' AND ",
            crate::queen_grants::queen_card!("d"),
            "))"
        )
    };
}
pub(crate) use operator_holds_release;

/// Whether the release of the task aliased `$task`, read at `$now`, is in the
/// hands of a granted command card that can still run (ADR 0331).
///
/// The card sits on work of the same repository that waits in Awaiting
/// release: this task, or another whose card a worker of the task's
/// repository filed. Its grant is less than a day old, the window
/// `COMMAND_RUN_WINDOW_SECONDS` watches a run for, and the card can still run
/// or is running and not yet read back (`card_still_to_run!`, ADR 0296). One
/// release ships everything merged on the repository's main, so the card
/// holds the whole line, not only the task it was filed on.
///
/// Neither Swarm's reminder nor its resting nudge goes to the releaser while
/// one stands. On 2026-12-20 a spare worker held such a card for its two
/// merged tasks, and both told the main worker, who releases a spare's work
/// (ADR 0252), that nothing recorded held them. A grant runs only in the
/// session that asked, so the main worker could do nothing with either.
///
/// ⚠️ `CROSS JOIN` FIXES THE ORDER: grants first, each card by its id. Left to
/// choose, the planner read every decision once for every task awaiting release,
/// four seconds a coordination pass on 2026-12-20, and the API answered
/// nothing else meanwhile.
macro_rules! granted_card_holds_release {
    ($task:literal, $now:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM decision_command_grants release_grant
              CROSS JOIN decision_requests granted_card
                ON granted_card.id = release_grant.decision_id
              JOIN tasks carded ON carded.id = release_grant.task_id
              JOIN worker_profiles card_worker ON card_worker.id = release_grant.worker_id
              WHERE release_grant.created_at > ",
            $now,
            " - 86400
                AND carded.state = 'awaiting_release' AND carded.removed_at IS NULL
                AND (carded.id = ",
            $task,
            ".id OR card_worker.repository = (SELECT assignee.repository
                     FROM worker_profiles assignee
                     WHERE assignee.id = ",
            $task,
            ".assigned_worker_id))
                AND ",
            $crate::release_card_holds::card_still_to_run!("granted_card"),
            ")"
        )
    };
}
pub(crate) use granted_card_holds_release;

// The day `granted_card_holds_release!` writes out, since `concat!` takes no
// constant.
const _: () = assert!(crate::COMMAND_RUN_WINDOW_SECONDS == 86_400);

/// What last started the wait of the stay aliased `$wait` again, during that
/// stay: the operator's answer to a card linked to it, or the end of a hold on
/// its release (ADR 0280). Queen's grant is not the operator's answer, so it
/// does not start the wait again; a withdrawn card does, since it no longer
/// holds the release.
macro_rules! wait_restarted_during_stay {
    ($wait:literal) => {
        concat!(
            "(SELECT MAX(restarted.at) FROM (
              SELECT ended_hold.ended_at AS at FROM release_holds ended_hold
              WHERE ",
            $crate::release_holds::release_hold_covers!(
                "ended_hold",
                concat!($wait, ".task_id"),
                concat!($wait, ".workspace")
            ),
            "
                AND ended_hold.ended_at >= ",
            $wait,
            ".parked_at
                AND (",
            $wait,
            ".left_at IS NULL OR ended_hold.ended_at <= ",
            $wait,
            ".left_at)
              UNION ALL
              -- The date it was held until, once it came (ADR 0293).
              SELECT ended_date.ended_at FROM release_dates ended_date
              WHERE ended_date.task_id = ",
            $wait,
            ".task_id AND ended_date.ended_at >= ",
            $wait,
            ".parked_at
                AND (",
            $wait,
            ".left_at IS NULL OR ended_date.ended_at <= ",
            $wait,
            ".left_at)
              UNION ALL
              SELECT COALESCE(answered.resolved_at, answered.withdrawn_at)
              FROM decision_requests answered
              WHERE (answered.id IN (SELECT decision_id FROM task_decision_membership
                                     WHERE task_id = ",
            $wait,
            ".task_id)
                     -- The operator's answer to a release card restarts the
                     -- wait of every task it names, not only the one it hangs
                     -- off (ADR 0230). Swarm taking a card down does not:
                     -- other work still waiting raises its card then
                     -- (ADR 0216).
                     OR (answered.state = 'resolved'
                         AND answered.id IN (SELECT named.decision_id
                                        FROM release_wait_card_tasks named
                                        WHERE named.task_id = ",
            $wait,
            ".task_id AND named.parked_sequence = ",
            $wait,
            ".parked_sequence)))
                AND ((answered.state = 'resolved' AND answered.granted_by_queen IS NULL)
                     OR answered.state = 'withdrawn')
                AND COALESCE(answered.resolved_at, answered.withdrawn_at) >= ",
            $wait,
            ".parked_at
                AND (",
            $wait,
            ".left_at IS NULL OR COALESCE(answered.resolved_at, answered.withdrawn_at) <= ",
            $wait,
            ".left_at)) restarted)"
        )
    };
}

/// How far back measured waits set a repository's slow tail, in seconds.
pub const RELEASE_WAIT_WINDOW_SECONDS: i64 = 30 * 24 * 60 * 60;

/// The most stays still in Awaiting Release read from git in one sweep.
const MAX_LIVE_READS: i64 = 64;

/// The most ended stays read in one sweep to fill the measured history.
///
/// A Hive taking this release has about 600 ended stays in its window and
/// none recorded. At 32 a sweep and a sweep every five minutes, the history
/// fills in under two hours, and no sweep runs more than a few hundred git
/// commands.
const MAX_BACKFILL_READS: i64 = 32;

/// The most recorded commits read for one stay.
const MAX_COMMITS_PER_READ: i64 = 64;

/// The most production deployment records read for one stay, newest first.
const MAX_DEPLOYMENTS_PER_READ: i64 = 8;

/// The most tasks one row names as waiting on the release, or merged beside it.
pub(crate) const MAX_NAMED_TASKS: usize = 5;

/// Every stay in Awaiting Release: the activity row that parked it, and when
/// it ended, which is the next state change and NULL while it lasts.
const RELEASE_STAYS: &str = "(SELECT entry.task_id AS task_id, entry.sequence AS parked_sequence,
              entry.occurred_at AS parked_at,
              (SELECT exit.occurred_at FROM task_activity exit
               WHERE exit.task_id = entry.task_id AND exit.sequence > entry.sequence
                 AND exit.kind = 'state_changed'
               ORDER BY exit.sequence LIMIT 1) AS left_at
       FROM task_activity entry
       WHERE entry.kind = 'state_changed' AND entry.to_state = 'awaiting_release')";

/// A stay to read from git: its task, when it was parked and left, where its
/// work is, and the commits it recorded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseWaitRead {
    pub task_id: TaskId,
    pub parked_sequence: i64,
    pub parked_at: i64,
    pub left_at: Option<i64>,
    pub workspace: String,
    pub commits: Vec<String>,
    /// The task's deployment records that name production, newest first.
    /// Git decides whether one carries the stay's merge (ADR 0216).
    pub deployments: Vec<ReleaseWaitDeployment>,
}

/// A production deployment record of a stay's task, as its recorder wrote it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseWaitDeployment {
    pub id: String,
    pub reference: String,
}

/// What a workspace's own refs said about a stay's commits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReleaseWaitMerge {
    /// Every recorded commit is on the default branch. The time is the latest
    /// of their merges, and the commit is the one that brought that one in.
    Merged {
        merged_at: i64,
        merge_commit: String,
        /// The production deployment record that names a commit carrying the
        /// merge. Merged work already serving waits for no release, so it
        /// raises no row, reminder or card (ADR 0216).
        served_by: Option<String>,
    },
    /// At least one recorded commit is not on the default branch.
    NotMerged,
}

/// Merged work that has waited long enough to name, before its row is raised.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergedWorkWaitingCandidate {
    pub task_id: TaskId,
    pub task_title: String,
    pub parked_sequence: i64,
    pub task_revision: i64,
    /// The operator's latest answer to a card on it during this stay, which
    /// starts the wait again (ADR 0181).
    pub restarted_at: Option<i64>,
    pub workspace: String,
    /// Who releases it: the worker Queen named, or else the assignee. A
    /// spare one hands it to its repository's main worker (ADR 0252).
    pub releaser: WorkerId,
    pub releaser_name: String,
    pub releaser_named: bool,
    /// The spare worker the releaser stands in for, if any.
    pub releaser_stands_in_for: Option<String>,
    /// The releaser's open session, or their latest one.
    pub session_id: WorkerSessionId,
    pub merge_commit: String,
    pub waited_seconds: i64,
    pub trigger: ReleaseWaitTrigger,
    /// The slow-tail threshold, and whether it was measured in this repository.
    pub slow_tail_seconds: i64,
    pub slow_tail_measured: bool,
    /// The other merged tasks in this workspace that also wait.
    pub also_waiting: Vec<TaskId>,
    /// The merged tasks in this workspace whose pending card waits on the
    /// operator. They raise nothing themselves (ADR 0181), but a release here
    /// carries them.
    pub held_for_operator: Vec<TaskId>,
    pub reminded: bool,
    pub card: ReleaseWaitCard,
}

/// Whether a pending card linked to the task is Queen's to grant. A task whose
/// pending card waits on the operator is never a candidate (ADR 0181).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseWaitCard {
    None,
    Queen,
}

/// What raising one candidate did.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MergedWorkWaitingRaise {
    /// A new row reached Queen.
    pub raised: bool,
    /// Swarm's reminder was written to the releaser.
    pub reminded: bool,
    /// The reminder was due and could not be written: the message queue was
    /// full. It is tried again on the next pass.
    pub reminder_deferred: bool,
}

/// Adds Swarm as a message sender, the merged-work attention kind, the record
/// of each stay's merge, and who releases each task (schema 232).
///
/// Two tables are rebuilt, because `SQLite` cannot widen a CHECK in place.
/// `coordinator_actions` has no table holding a key into it.
/// `task_messages` has two, `task_message_deliveries` and
/// `task_returned_reviews`, and `legacy_alter_table` keeps their keys naming
/// `task_messages`, so they point at the new table when it takes the name.
/// Foreign keys are off for the migration and checked after it commits.
pub(crate) fn migrate_release_waits(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    let has =
        |sql: &str| -> rusqlite::Result<bool> { transaction.query_row(sql, [], |row| row.get(0)) };
    let foreign_tables = has("SELECT COUNT(*) = 2 FROM sqlite_master
         WHERE type = 'table' AND name IN ('tasks', 'worker_profiles')")?;
    // A narrow historical fixture holds only the tables its own step tests.
    // It cannot hold coordinator rows or messages, so it only advances.
    if !foreign_tables {
        return transaction.pragma_update(None, "user_version", version);
    }
    widen_coordinator_actions(transaction, &has)?;
    widen_task_messages(transaction, &has)?;
    create_release_wait_tables(transaction)?;
    transaction.pragma_update(None, "user_version", version)
}

/// Adds the merged-work attention kind to `coordinator_actions`, once.
fn widen_coordinator_actions(
    transaction: &rusqlite::Transaction<'_>,
    has: &dyn Fn(&str) -> rusqlite::Result<bool>,
) -> rusqlite::Result<()> {
    let actions_widened = has("SELECT NOT EXISTS(SELECT 1 FROM sqlite_master
         WHERE type = 'table' AND name = 'coordinator_actions')
         OR EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table'
                   AND name = 'coordinator_actions' AND sql LIKE '%merged_work_waiting_attention%')")?;
    if !actions_widened {
        transaction.execute_batch(
            "PRAGMA legacy_alter_table = ON;
             ALTER TABLE coordinator_actions RENAME TO coordinator_actions_v231;
             CREATE TABLE coordinator_actions (
                 id TEXT PRIMARY KEY,
                 idempotency_key TEXT NOT NULL UNIQUE,
                 kind TEXT NOT NULL CHECK (kind IN ('wake_assigned_worker','stale_owned_work_attention','owned_work_worker_exited_attention','assigned_ready_work_not_started_attention','worker_filed_draft_attention','decision_deadline_passed_attention','owned_work_never_briefed_attention','reviewed_work_without_evidence_attention','blocked_work_unattended_attention','evidenced_work_not_closed_attention','worker_cannot_start_attention','merged_work_waiting_attention')),
                 worker_id TEXT NOT NULL REFERENCES worker_profiles(id),
                 task_id TEXT REFERENCES tasks(id) ON DELETE CASCADE,
                 session_id TEXT,
                 evidence_revision INTEGER,
                 observed_age_seconds INTEGER,
                 state TEXT NOT NULL CHECK (state IN ('queued','running','completed','uncertain','cancelled')),
                 reason TEXT NOT NULL,
                 attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 1),
                 attempted_at INTEGER,
                 finished_at INTEGER,
                 created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                 updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
                 -- ⚠️ ONLY the worker-scoped kind may omit a task. Without this a
                 -- task-scoped attention could silently lose its task and read as a
                 -- worker-level condition, which is the opposite of the fix.
                 CHECK (task_id IS NOT NULL OR kind = 'worker_cannot_start_attention')
             );
             INSERT INTO coordinator_actions (
                 id, idempotency_key, kind, worker_id, task_id, session_id,
                 evidence_revision, observed_age_seconds, state, reason,
                 attempts, attempted_at, finished_at, created_at, updated_at
             ) SELECT id, idempotency_key, kind, worker_id, task_id, session_id,
                      evidence_revision, observed_age_seconds, state, reason,
                      attempts, attempted_at, finished_at, created_at, updated_at
               FROM coordinator_actions_v231;
             DROP TABLE coordinator_actions_v231;
             CREATE INDEX coordinator_actions_queue
                 ON coordinator_actions(state, created_at, id);
             CREATE INDEX coordinator_actions_by_task
                 ON coordinator_actions(task_id, kind);
             PRAGMA legacy_alter_table = OFF;",
        )?;
    }
    Ok(())
}

/// Adds Swarm as a sender to `task_messages`, once, writing only to a worker.
fn widen_task_messages(
    transaction: &rusqlite::Transaction<'_>,
    has: &dyn Fn(&str) -> rusqlite::Result<bool>,
) -> rusqlite::Result<()> {
    let messages_widened = has("SELECT NOT EXISTS(SELECT 1 FROM sqlite_master
         WHERE type = 'table' AND name = 'task_messages')
         OR EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table'
                   AND name = 'task_messages' AND sql LIKE '%''swarm''%')")?;
    if !messages_widened {
        transaction.execute_batch(
            "PRAGMA legacy_alter_table = ON;
             ALTER TABLE task_messages RENAME TO task_messages_v231;
             CREATE TABLE task_messages (
                 id TEXT PRIMARY KEY,
                 task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                 sender TEXT NOT NULL CHECK (sender IN ('queen','worker','operator','swarm')),
                 recipient TEXT NOT NULL CHECK (recipient IN ('queen','worker')),
                 sender_worker_id TEXT REFERENCES worker_profiles(id) ON DELETE SET NULL,
                 recipient_worker_id TEXT REFERENCES worker_profiles(id) ON DELETE SET NULL,
                 body TEXT NOT NULL,
                 created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                 delivered_at INTEGER,
                 delivered_session_id TEXT,
                 CHECK (NOT (sender = 'worker' AND recipient = 'worker')),
                 -- Swarm's reminder goes to a worker and to nobody else.
                 CHECK (sender <> 'swarm' OR recipient = 'worker')
             );
             INSERT INTO task_messages (
                 id, task_id, sender, recipient, sender_worker_id, recipient_worker_id,
                 body, created_at, delivered_at, delivered_session_id
             ) SELECT id, task_id, sender, recipient, sender_worker_id, recipient_worker_id,
                      body, created_at, delivered_at, delivered_session_id
               FROM task_messages_v231;
             DROP TABLE task_messages_v231;
             CREATE INDEX task_messages_by_task
                 ON task_messages(task_id, created_at);
             CREATE INDEX task_messages_undelivered
                 ON task_messages(recipient_worker_id) WHERE delivered_at IS NULL;
             PRAGMA legacy_alter_table = OFF;",
        )?;
    }
    Ok(())
}

/// The record of each stay's merge, and who releases each parked task.
fn create_release_wait_tables(transaction: &rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "-- One row per stay in Awaiting Release whose merge git was asked about.
         -- A stay is named by the activity row that parked it, so a task parked
         -- twice has two rows and the second does not inherit the first's
         -- reminder.
         CREATE TABLE IF NOT EXISTS release_waits (
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             parked_sequence INTEGER NOT NULL,
             parked_at INTEGER NOT NULL,
             workspace TEXT NOT NULL,
             merged_at INTEGER,
             merge_commit TEXT,
             left_at INTEGER,
             read_at INTEGER NOT NULL,
             reminded_at INTEGER,
             PRIMARY KEY (task_id, parked_sequence),
             CHECK ((merged_at IS NULL) = (merge_commit IS NULL)),
             CHECK (merge_commit IS NULL OR length(merge_commit) BETWEEN 7 AND 64)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS release_waits_measured
             ON release_waits(workspace, left_at) WHERE merged_at IS NOT NULL;
         -- Who releases a task in Awaiting Release, when Queen named someone
         -- other than its assignee. Cleared whenever the task enters or leaves
         -- that state, so a name never outlives the stay it was given for.
         CREATE TABLE IF NOT EXISTS task_releasers (
             task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
             worker_id TEXT NOT NULL REFERENCES worker_profiles(id),
             named_at INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )
}

/// Names the worker who releases a task as Queen parks it, inside the
/// transition that parks it, or clears the name when it enters or leaves
/// Awaiting Release without one.
pub(crate) fn name_releaser(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    releaser: Option<WorkerId>,
    now: i64,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "DELETE FROM task_releasers WHERE task_id = ?1",
        [task_id.to_string()],
    )?;
    let Some(worker_id) = releaser else {
        return Ok(());
    };
    let eligible: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_profiles
         WHERE id = ?1 AND archived_at IS NULL AND role <> 'queen')",
        [worker_id.to_string()],
        |row| row.get(0),
    )?;
    if !eligible {
        return Err(TaskStoreError::ReleaserNotAWorker);
    }
    transaction.execute(
        "INSERT INTO task_releasers(task_id, worker_id, named_at) VALUES (?1, ?2, ?3)",
        params![task_id.to_string(), worker_id.to_string(), now],
    )?;
    Ok(())
}

/// Whether Queen named this worker to release this task, which is in Awaiting
/// Release now. The name alone, as the delivery rule reads it: a main worker
/// standing in for a spare one (ADR 0252) is not named.
pub(crate) fn is_named_releaser(
    connection: &rusqlite::Connection,
    task_id: TaskId,
    worker_id: WorkerId,
) -> Result<bool, TaskStoreError> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_releasers named
         JOIN tasks task ON task.id = named.task_id
         WHERE named.task_id = ?1 AND named.worker_id = ?2
           AND task.state = 'awaiting_release' AND task.removed_at IS NULL)",
        params![task_id.to_string(), worker_id.to_string()],
        |row| row.get(0),
    )?)
}

/// Whether this worker releases this task, which is in Awaiting Release now,
/// in its assignee's place: Queen named it, or it is the main worker standing
/// in for the spare worker who would (ADR 0252).
pub(crate) fn releases_in_place_of_assignee(
    connection: &rusqlite::Connection,
    task_id: TaskId,
    worker_id: WorkerId,
) -> Result<bool, TaskStoreError> {
    Ok(connection.query_row(
        concat!(
            "SELECT EXISTS(SELECT 1 FROM tasks task
             LEFT JOIN task_releasers named ON named.task_id = task.id
             LEFT JOIN worker_profiles named_worker
               ON named_worker.id = named.worker_id AND named_worker.archived_at IS NULL
             JOIN worker_profiles chosen
               ON chosen.id = COALESCE(named_worker.id, task.assigned_worker_id)
             WHERE task.id = ?1
               AND task.state = 'awaiting_release' AND task.removed_at IS NULL
               AND (named.worker_id = ?2 OR (",
            spare!("chosen"),
            " AND ",
            main_of!("chosen"),
            " = ?2)))"
        ),
        params![task_id.to_string(), worker_id.to_string()],
        |row| row.get(0),
    )?)
}

impl TaskStore {
    /// The stays the next sweep should read from git: every stay still in
    /// Awaiting Release, then a bounded batch of ended stays the measured
    /// history lacks.
    ///
    /// Only stays whose task recorded commits Swarm found. One with none has
    /// nothing git can place on a branch.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn release_wait_reads(&self, now: i64) -> Result<Vec<ReleaseWaitRead>, TaskStoreError> {
        let connection = self.connection()?;
        let live = format!(
            "SELECT stay.task_id, stay.parked_sequence, stay.parked_at, stay.left_at, task.workspace
             FROM {RELEASE_STAYS} stay
             JOIN tasks task ON task.id = stay.task_id AND task.removed_at IS NULL
             WHERE stay.left_at IS NULL AND task.state = 'awaiting_release'
               AND EXISTS(SELECT 1 FROM task_commits c
                          WHERE c.task_id = stay.task_id AND c.verdict = 'present')
             ORDER BY stay.parked_sequence LIMIT ?1"
        );
        // An ended stay is read again when its last read came before it ended:
        // its merge may have landed between the last live read and the release.
        let ended = format!(
            "SELECT stay.task_id, stay.parked_sequence, stay.parked_at, stay.left_at, task.workspace
             FROM {RELEASE_STAYS} stay
             JOIN tasks task ON task.id = stay.task_id AND task.removed_at IS NULL
             LEFT JOIN release_waits wait
               ON wait.task_id = stay.task_id AND wait.parked_sequence = stay.parked_sequence
             WHERE stay.left_at IS NOT NULL AND stay.left_at >= ?2 - {RELEASE_WAIT_WINDOW_SECONDS}
               AND (wait.task_id IS NULL OR wait.read_at < stay.left_at)
               AND EXISTS(SELECT 1 FROM task_commits c
                          WHERE c.task_id = stay.task_id AND c.verdict = 'present')
             ORDER BY stay.left_at DESC, stay.parked_sequence LIMIT ?1"
        );
        let stay = |row: &rusqlite::Row<'_>| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, String>(4)?,
            ))
        };
        let mut stays = connection
            .prepare(&live)?
            .query_map([MAX_LIVE_READS], stay)?
            .collect::<Result<Vec<_>, _>>()?;
        stays.extend(
            connection
                .prepare(&ended)?
                .query_map([MAX_BACKFILL_READS, now], stay)?
                .collect::<Result<Vec<_>, _>>()?,
        );
        let mut reads = Vec::with_capacity(stays.len());
        for (task_id, parked_sequence, parked_at, left_at, workspace) in stays {
            let task_id = TaskId::from_str(&task_id).map_err(|_| {
                TaskStoreError::IntegrityFailure("invalid task id in a release stay".into())
            })?;
            let mut commits = connection.prepare(
                "SELECT sha FROM task_commits WHERE task_id = ?1 AND verdict = 'present'
                 ORDER BY recorded_at, sha LIMIT ?2",
            )?;
            let commits = commits
                .query_map(params![task_id.to_string(), MAX_COMMITS_PER_READ], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut deployments = connection.prepare(
                "SELECT id, environment, reference FROM task_deployments
                 WHERE task_id = ?1 ORDER BY deployed_at DESC, id LIMIT ?2",
            )?;
            let deployments = deployments
                .query_map(
                    params![task_id.to_string(), MAX_DEPLOYMENTS_PER_READ],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )?
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|(_, environment, _)| {
                    swarm_domain::deployment_names_production(environment)
                })
                .map(|(id, _, reference)| ReleaseWaitDeployment { id, reference })
                .collect();
            reads.push(ReleaseWaitRead {
                task_id,
                parked_sequence,
                parked_at,
                left_at,
                workspace,
                commits,
                deployments,
            });
        }
        Ok(reads)
    }

    /// Records what git said about each stay, in one transaction.
    ///
    /// The end of each stay is read from the activity trail here, not taken
    /// from the read: a task released between the read and this write would
    /// otherwise be recorded as still waiting and never measured. Stays that
    /// ended before the measured window are dropped, which is what bounds this
    /// table.
    ///
    /// # Errors
    /// Returns a persistence error. Nothing is written when one fails.
    pub fn record_release_waits(
        &self,
        observed: &[(ReleaseWaitRead, ReleaseWaitMerge)],
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let stay_end = "(SELECT exit.occurred_at FROM task_activity exit
              WHERE exit.task_id = release_waits.task_id
                AND exit.sequence > release_waits.parked_sequence
                AND exit.kind = 'state_changed'
              ORDER BY exit.sequence LIMIT 1)";
        for (read, merge) in observed {
            let (merged_at, merge_commit, served_by) = match merge {
                ReleaseWaitMerge::Merged {
                    merged_at,
                    merge_commit,
                    served_by,
                } => (
                    Some(*merged_at),
                    Some(merge_commit.as_str()),
                    served_by.as_deref(),
                ),
                ReleaseWaitMerge::NotMerged => (None, None, None),
            };
            transaction.execute(
                "INSERT INTO release_waits
                     (task_id, parked_sequence, parked_at, workspace, merged_at, merge_commit,
                      served_by, read_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (task_id, parked_sequence) DO UPDATE SET
                     workspace = excluded.workspace, merged_at = excluded.merged_at,
                     merge_commit = excluded.merge_commit, served_by = excluded.served_by,
                     read_at = excluded.read_at",
                params![
                    read.task_id.to_string(),
                    read.parked_sequence,
                    read.parked_at,
                    read.workspace,
                    merged_at,
                    merge_commit,
                    served_by,
                    now,
                ],
            )?;
        }
        transaction.execute(
            &format!("UPDATE release_waits SET left_at = {stay_end} WHERE left_at IS NULL"),
            [],
        )?;
        transaction.execute(
            "DELETE FROM release_waits WHERE left_at < ?1",
            [now - RELEASE_WAIT_WINDOW_SECONDS],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Merged work that has waited long enough to name: at most one per
    /// workspace, the one that has waited longest.
    ///
    /// A workspace whose row Queen already holds is skipped, unless that row's
    /// reminder is still owed, so a full message queue delays the reminder
    /// rather than losing it.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn merged_work_waiting_candidates(
        &self,
        now: i64,
    ) -> Result<Vec<MergedWorkWaitingCandidate>, TaskStoreError> {
        let connection = self.connection()?;
        let tails = slow_tails(&connection, now)?;
        let rows = waiting_rows(&connection, now)?;
        // The operator holds a release line whose release card is pending, as
        // they hold a task whose own card is (ADR 0205).
        let carded = crate::release_cards::workspaces_with_a_release_card(&connection)?;
        let mut by_workspace: HashMap<String, Vec<(WaitingRow, ReleaseWaitTrigger, i64)>> =
            HashMap::new();
        let mut held_for_operator: HashMap<String, Vec<TaskId>> = HashMap::new();
        for row in rows {
            // Queen named the task this waits for, so she is not asked what it
            // waits for, nor its releaser to release it (ADR 0280). A granted
            // card that can still run is the release in hand (ADR 0331).
            if row.held_by == "task" || row.held_by == "granted" || carded.contains(&row.workspace)
            {
                continue;
            }
            // The operator already has its card in Needs you: neither Queen
            // nor the releaser is told while it is pending (ADR 0181).
            if row.held_by == "operator" {
                if let Ok(task) = TaskId::from_str(&row.task_id) {
                    held_for_operator
                        .entry(row.workspace.clone())
                        .or_default()
                        .push(task);
                }
                continue;
            }
            let waited =
                now - release_wait_started_at(row.merged_at, row.parked_at, row.restarted_at);
            let (tail, _) = tails
                .get(&row.workspace)
                .copied()
                .unwrap_or((UNMEASURED_TAIL_SECONDS, false));
            if let Some(trigger) = release_wait_trigger(waited, row.others_waiting, tail) {
                by_workspace
                    .entry(row.workspace.clone())
                    .or_default()
                    .push((row, trigger, waited));
            }
        }
        let mut candidates = Vec::new();
        for (workspace, mut waiting) in by_workspace {
            // Longest first; the earlier park breaks a tie.
            waiting.sort_by(|a, b| {
                b.2.cmp(&a.2)
                    .then(a.0.parked_sequence.cmp(&b.0.parked_sequence))
            });
            let also_waiting = waiting
                .iter()
                .skip(1)
                .filter_map(|(row, _, _)| TaskId::from_str(&row.task_id).ok())
                .collect::<Vec<_>>();
            let Some((row, trigger, waited)) = waiting.into_iter().next() else {
                continue;
            };
            // One row per workspace. The task that holds it is raised again
            // only while its reminder is still owed.
            if let Some(holder) = &row.workspace_held_by
                && (holder != &row.task_id || row.reminded)
            {
                continue;
            }
            let Some(session) = row.session_id.as_deref() else {
                // A releaser who has never had a session cannot be reached.
                // Rare enough that the row would only report it; skipping
                // leaves Queen's ordinary view of the task to show it.
                continue;
            };
            let invalid = |what: &str| {
                TaskStoreError::IntegrityFailure(format!("invalid {what} in a release wait"))
            };
            let (slow_tail_seconds, slow_tail_measured) = tails
                .get(&workspace)
                .copied()
                .unwrap_or((UNMEASURED_TAIL_SECONDS, false));
            let held_for_operator = held_for_operator.remove(&workspace).unwrap_or_default();
            candidates.push(MergedWorkWaitingCandidate {
                task_id: TaskId::from_str(&row.task_id).map_err(|_| invalid("task id"))?,
                task_title: row.task_title,
                parked_sequence: row.parked_sequence,
                task_revision: row.task_revision,
                restarted_at: row.restarted_at,
                workspace,
                releaser: WorkerId::from_str(&row.releaser).map_err(|_| invalid("worker id"))?,
                releaser_name: row.releaser_name,
                releaser_named: row.releaser_named,
                releaser_stands_in_for: row.releaser_stands_in_for,
                session_id: WorkerSessionId::from_str(session)
                    .map_err(|_| invalid("session id"))?,
                merge_commit: row.merge_commit,
                waited_seconds: waited,
                trigger,
                slow_tail_seconds,
                slow_tail_measured,
                also_waiting,
                held_for_operator,
                reminded: row.reminded,
                card: if row.held_by == "queen" {
                    ReleaseWaitCard::Queen
                } else {
                    ReleaseWaitCard::None
                },
            });
        }
        candidates.sort_by(|a, b| a.workspace.cmp(&b.workspace));
        Ok(candidates)
    }

    /// Raises one candidate's row for Queen and, once per stay, Swarm's
    /// reminder to whoever releases it, in one transaction that first checks
    /// the stay is still the one the candidate read.
    ///
    /// # Errors
    /// Returns a persistence error. A full message queue is not one: the row
    /// is still raised and the reminder waits for the next pass.
    pub fn record_merged_work_waiting_attention(
        &self,
        candidate: &MergedWorkWaitingCandidate,
        now: i64,
    ) -> Result<MergedWorkWaitingRaise, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let still_waiting: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks task
             JOIN release_waits wait ON wait.task_id = task.id
             WHERE task.id = ?1 AND task.state = 'awaiting_release' AND task.removed_at IS NULL
               AND task.updated_at = ?2 AND wait.parked_sequence = ?3
               AND wait.left_at IS NULL AND wait.merge_commit = ?4
               AND wait.served_by IS NULL)",
            params![
                candidate.task_id.to_string(),
                candidate.task_revision,
                candidate.parked_sequence,
                candidate.merge_commit,
            ],
            |row| row.get(0),
        )?;
        if !still_waiting {
            transaction.commit()?;
            return Ok(MergedWorkWaitingRaise::default());
        }
        let mut outcome = MergedWorkWaitingRaise::default();
        if !candidate.reminded {
            let reminder = reminder_text(candidate);
            match TaskStore::insert_task_message(
                &transaction,
                candidate.task_id,
                MessageEnd::swarm(),
                MessageEnd::worker(candidate.releaser),
                &reminder,
                now,
            ) {
                Ok(_) => {
                    transaction.execute(
                        "UPDATE release_waits SET reminded_at = ?3
                         WHERE task_id = ?1 AND parked_sequence = ?2",
                        params![
                            candidate.task_id.to_string(),
                            candidate.parked_sequence,
                            now
                        ],
                    )?;
                    outcome.reminded = true;
                }
                Err(TaskStoreError::TaskMessageQueueFull) => outcome.reminder_deferred = true,
                Err(error) => return Err(error),
            }
        }
        let waiting_on_it = tasks_waiting_on(&transaction, candidate.task_id)?;
        let reason = attention_reason(candidate, &waiting_on_it, outcome);
        let changed = transaction.execute(
            "INSERT OR IGNORE INTO coordinator_actions
                 (id, idempotency_key, kind, worker_id, task_id, session_id,
                  evidence_revision, observed_age_seconds, state, reason,
                  finished_at, updated_at)
             VALUES (?1, ?2, 'merged_work_waiting_attention', ?3, ?4, ?5, ?6, ?7,
                     'completed', ?8, ?9, ?9)",
            params![
                Uuid::now_v7().to_string(),
                row_key(candidate),
                candidate.releaser.to_string(),
                candidate.task_id.to_string(),
                candidate.session_id.to_string(),
                candidate.task_revision,
                candidate.waited_seconds,
                reason,
                now,
            ],
        )?;
        outcome.raised = changed == 1;
        transaction.commit()?;
        Ok(outcome)
    }
}

/// One row for each time the wait starts, so the pass after an answer raises a
/// new one even when the task itself has not changed (ADR 0278).
fn row_key(candidate: &MergedWorkWaitingCandidate) -> String {
    let stay = format!(
        "merged-work-waiting:{}:{}:{}",
        candidate.task_id, candidate.parked_sequence, candidate.task_revision
    );
    match candidate.restarted_at {
        Some(answered_at) => format!("{stay}:{answered_at}"),
        None => stay,
    }
}

pub(crate) struct WaitingRow {
    pub(crate) task_id: String,
    pub(crate) task_title: String,
    pub(crate) parked_sequence: i64,
    pub(crate) task_revision: i64,
    pub(crate) workspace: String,
    pub(crate) releaser: String,
    pub(crate) releaser_name: String,
    pub(crate) releaser_named: bool,
    session_id: Option<String>,
    pub(crate) merge_commit: String,
    pub(crate) merged_at: i64,
    pub(crate) parked_at: i64,
    pub(crate) others_waiting: bool,
    reminded: bool,
    workspace_held_by: Option<String>,
    /// What its release waits for: the operator's card, a task Queen named
    /// (ADR 0280), a granted card that can still run (ADR 0331), a card that
    /// is Queen's to grant, or nothing recorded.
    pub(crate) held_by: String,
    pub(crate) restarted_at: Option<i64>,
    /// The spare worker the main worker releases it for (ADR 0252).
    pub(crate) releaser_stands_in_for: Option<String>,
    /// Queen's latest go on it that carried its command (ADR 0203). A go in
    /// words alone is not a stored fact.
    pub(crate) queen_go_at: Option<i64>,
    /// When she last recorded in words what holds it, while that record
    /// stands (ADR 0251).
    pub(crate) queen_hold_at: Option<i64>,
}

impl WaitingRow {
    /// Whether Queen has said what this release waits for: a task she named
    /// (ADR 0280), or a reason in words given since its wait last started. The
    /// operator's answer starts it again, so a reason from before that answer
    /// says nothing about the wait after it.
    pub(crate) fn queen_says_what_holds_it(&self) -> bool {
        self.held_by == "task"
            || self.queen_hold_at.is_some_and(|recorded| {
                self.restarted_at
                    .is_none_or(|restarted| recorded >= restarted)
            })
    }
}

/// Each workspace's slow-tail threshold and whether it was measured there.
pub(crate) fn slow_tails(
    connection: &rusqlite::Connection,
    now: i64,
) -> Result<HashMap<String, (i64, bool)>, TaskStoreError> {
    // A stay that ended before its merge did not wait on a release. The wait
    // is measured on the clock the live row uses, so time spent on the
    // operator's card does not lengthen the repository's threshold.
    let mut statement = connection.prepare(concat!(
        "SELECT wait.workspace, wait.left_at, wait.merged_at, wait.parked_at, ",
        wait_restarted_during_stay!("wait"),
        " FROM release_waits wait
         WHERE wait.merged_at IS NOT NULL AND wait.left_at IS NOT NULL
           AND wait.merged_at <= wait.left_at AND wait.left_at >= ?1"
    ))?;
    let mut waits: HashMap<String, Vec<i64>> = HashMap::new();
    for row in statement.query_map([now - RELEASE_WAIT_WINDOW_SECONDS], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)? - release_wait_started_at(row.get(2)?, row.get(3)?, row.get(4)?),
        ))
    })? {
        let (workspace, wait) = row?;
        waits.entry(workspace).or_default().push(wait);
    }
    Ok(waits
        .into_iter()
        .map(|(workspace, waits)| {
            let measured = waits.len() >= swarm_domain::MIN_MEASURED_WAITS;
            (
                workspace,
                (release_wait_slow_tail_seconds(&waits), measured),
            )
        })
        .collect())
}

/// The unfinished tasks recorded as waiting on this one, by id and title.
fn tasks_waiting_on(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
) -> Result<Vec<(String, String)>, TaskStoreError> {
    let mut statement = transaction.prepare(
        "SELECT waiting.id, waiting.title FROM task_prerequisites link
         JOIN tasks waiting ON waiting.id = link.task_id
         WHERE link.prerequisite_id = ?1 AND waiting.removed_at IS NULL
           AND waiting.state NOT IN ('completed', 'abandoned')
         ORDER BY waiting.id LIMIT ?2",
    )?;
    let rows = statement
        .query_map(
            params![
                task_id.to_string(),
                i64::try_from(MAX_NAMED_TASKS + 1).unwrap_or(i64::MAX)
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(crate) fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// What the release of the task aliased `$task`, read at `$now`, waits for, as
/// `WaitingRow::held_by` names it.
macro_rules! what_holds_release {
    ($task:literal, $now:literal) => {
        concat!(
            "CASE
                WHEN ",
            $crate::release_waits::operator_holds_release!($task),
            " THEN 'operator'
                WHEN ",
            $crate::release_holds::release_is_held!($task),
            " THEN 'task'
                WHEN ",
            $crate::release_waits::granted_card_holds_release!($task, $now),
            " THEN 'granted'
                WHEN EXISTS(SELECT 1 FROM decision_requests d
                     WHERE d.id IN (SELECT decision_id FROM task_decision_membership
                                    WHERE task_id = ",
            $task,
            ".id)
                       AND d.state = 'pending' AND ",
            $crate::queen_grants::queen_card!("d"),
            ") THEN 'queen'
                ELSE 'none' END"
        )
    };
}

/// Every live stay whose work has merged, with what deciding on it needs,
/// read at `now`.
pub(crate) fn waiting_rows(
    connection: &rusqlite::Connection,
    now: i64,
) -> rusqlite::Result<Vec<WaitingRow>> {
    let mut statement = connection.prepare(concat!(
        "SELECT task.id, task.title, wait.parked_sequence, task.updated_at, wait.workspace,
                releaser.id, releaser.name, named_worker.id IS NOT NULL,
                (SELECT session.session_id FROM worker_sessions session
                 WHERE session.worker_id = releaser.id
                 ORDER BY session.ended_at IS NULL DESC, session.started_at DESC
                 LIMIT 1),
                wait.merge_commit, wait.merged_at, wait.parked_at,
                EXISTS(SELECT 1 FROM task_prerequisites link
                       JOIN tasks waiting ON waiting.id = link.task_id
                       WHERE link.prerequisite_id = task.id AND waiting.removed_at IS NULL
                         AND waiting.state NOT IN ('completed', 'abandoned')),
                wait.reminded_at IS NOT NULL,
                (SELECT held.id FROM coordinator_actions action
                 JOIN tasks held ON held.id = action.task_id
                 JOIN release_waits held_wait ON held_wait.task_id = held.id
                 WHERE held_wait.workspace = wait.workspace
                   AND held_wait.left_at IS NULL
                   -- A row that no longer stands holds nothing (ADR 0181).
                   AND ",
        merged_row_stands!("action", "held"),
        "
                 ORDER BY action.id LIMIT 1),
                ",
        what_holds_release!("task", "?1"),
        ",
                ",
        wait_restarted_during_stay!("wait"),
        ",
                CASE WHEN releaser.id <> chosen.id THEN chosen.name END,
                (SELECT MAX(go.created_at) FROM task_messages carried
                 JOIN queen_go_commands go ON go.message_id = carried.id
                 WHERE carried.task_id = task.id),
                CASE WHEN ",
        queen_holds_release!("task"),
        " THEN (SELECT MAX(hold.recorded_at) FROM queen_task_review_receipts hold
                        WHERE hold.task_id = task.id) END
         FROM release_waits wait
         JOIN tasks task ON task.id = wait.task_id
         LEFT JOIN task_releasers named ON named.task_id = task.id
         LEFT JOIN worker_profiles named_worker
           ON named_worker.id = named.worker_id AND named_worker.archived_at IS NULL
         JOIN worker_profiles chosen
           ON chosen.id = COALESCE(named_worker.id, task.assigned_worker_id)
         -- A spare worker's release goes to its repository's main worker,
         -- whom Swarm wakes (ADR 0252).
         JOIN worker_profiles releaser
           ON releaser.id = CASE WHEN ",
        spare!("chosen"),
        " THEN ",
        main_of!("chosen"),
        " ELSE chosen.id END
         WHERE wait.left_at IS NULL AND wait.merged_at IS NOT NULL
           -- Merged work already serving in production waits for no release
           -- (ADR 0216).
           AND wait.served_by IS NULL
           AND task.state = 'awaiting_release' AND task.removed_at IS NULL
           AND wait.parked_sequence = (
               SELECT MAX(latest.sequence) FROM task_activity latest
               WHERE latest.task_id = task.id AND latest.kind = 'state_changed')
         ORDER BY wait.workspace, task.id"
    ))?;
    statement
        .query_map([now], |row| {
            Ok(WaitingRow {
                task_id: row.get(0)?,
                task_title: row.get(1)?,
                parked_sequence: row.get(2)?,
                task_revision: row.get(3)?,
                workspace: row.get(4)?,
                releaser: row.get(5)?,
                releaser_name: row.get(6)?,
                releaser_named: row.get(7)?,
                session_id: row.get(8)?,
                merge_commit: row.get(9)?,
                merged_at: row.get(10)?,
                parked_at: row.get(11)?,
                others_waiting: row.get(12)?,
                reminded: row.get(13)?,
                workspace_held_by: row.get(14)?,
                held_by: row.get(15)?,
                restarted_at: row.get(16)?,
                releaser_stands_in_for: row.get(17)?,
                queen_go_at: row.get(18)?,
                queen_hold_at: row.get(19)?,
            })
        })?
        .collect()
}

/// What the row tells Queen. Everything in it is a stored fact; it says
/// nothing about CI on the merge or her go, because neither is stored.
fn attention_reason(
    candidate: &MergedWorkWaitingCandidate,
    waiting_on_it: &[(String, String)],
    outcome: MergedWorkWaitingRaise,
) -> String {
    let mut reason = format!(
        "Merged work has waited {} for its release: commit {} is on the default branch and the task is still in Awaiting release. ",
        release_wait_duration(candidate.waited_seconds),
        short(&candidate.merge_commit),
    );
    match candidate.trigger {
        ReleaseWaitTrigger::HoldingOthers => reason.push_str(
            "Raised because unfinished work waits on it and 30 minutes have passed since the merge. ",
        ),
        ReleaseWaitTrigger::SlowTail if candidate.slow_tail_measured => {
            let _ = write!(
                reason,
                "Raised because it has waited longer than 90% of this repository's release waits in the last 30 days ({}). ",
                release_wait_duration(candidate.slow_tail_seconds)
            );
        }
        ReleaseWaitTrigger::SlowTail => reason.push_str(
            "Raised because it has waited more than a day; this repository has too few measured releases to set its own threshold. ",
        ),
    }
    reason.push_str(&releaser_line(candidate));
    reason.push_str(if outcome.reminded {
        "Swarm reminded them once, as Swarm, not as you; the reminder authorises nothing. "
    } else if outcome.reminder_deferred {
        "Swarm's reminder to them is waiting: the message queue is full. "
    } else {
        "Swarm already reminded them during this stay. "
    });
    if !waiting_on_it.is_empty() {
        let named = waiting_on_it
            .iter()
            .take(MAX_NAMED_TASKS)
            .map(|(id, title)| format!("{id} \"{title}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let more = if waiting_on_it.len() > MAX_NAMED_TASKS {
            " and more"
        } else {
            ""
        };
        let _ = write!(reason, "Waiting on it: {named}{more}. ");
    }
    if !candidate.also_waiting.is_empty() {
        let named = candidate
            .also_waiting
            .iter()
            .take(MAX_NAMED_TASKS)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let more = if candidate.also_waiting.len() > MAX_NAMED_TASKS {
            " and more"
        } else {
            ""
        };
        let _ = write!(
            reason,
            "Also merged and waiting in this repository: {named}{more}. "
        );
    }
    if !candidate.held_for_operator.is_empty() {
        let named = candidate
            .held_for_operator
            .iter()
            .take(MAX_NAMED_TASKS)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let more = if candidate.held_for_operator.len() > MAX_NAMED_TASKS {
            " and more"
        } else {
            ""
        };
        let _ = write!(
            reason,
            "Also merged in this repository and waiting on the operator's pending card: {named}{more}. A release here carries them too. "
        );
    }
    reason.push_str(match candidate.card {
        ReleaseWaitCard::None => {
            "No pending card is linked to it, so nothing about it is in the operator's Needs you. If its release needs the operator, it waits until a card is filed. "
        }
        ReleaseWaitCard::Queen => "A pending card linked to it is yours to grant. ",
    });
    reason.push_str("Swarm has not told the operator; whether to is yours.");
    reason
}

/// Who releases it, as Queen's row says it.
fn releaser_line(candidate: &MergedWorkWaitingCandidate) -> String {
    match &candidate.releaser_stands_in_for {
        Some(spare) => format!(
            "Releases it: {} (the main worker here, in place of {spare}, a spare worker). ",
            candidate.releaser_name
        ),
        None => format!(
            "Releases it: {} ({}). ",
            candidate.releaser_name,
            if candidate.releaser_named {
                "you named them"
            } else {
                "its assignee; you named nobody else"
            }
        ),
    }
}

/// Swarm's one reminder to whoever releases the task.
fn reminder_text(candidate: &MergedWorkWaitingCandidate) -> String {
    format!(
        "Swarm reminder, not an instruction. Task {} \"{}\" is merged (commit {}) and has waited {} for its release in Awaiting release. You are {}. This message authorises nothing. If Queen's go covers this release, release it the way its repository releases. If it does not, or something holds the release, tell Queen on this task with swarm_message_queen what it waits on. Swarm sends this once per stay.",
        candidate.task_id,
        candidate.task_title,
        short(&candidate.merge_commit),
        release_wait_duration(candidate.waited_seconds),
        match &candidate.releaser_stands_in_for {
            Some(spare) => format!(
                "the main worker of its repository, releasing it in place of {spare}, a spare worker"
            ),
            None if candidate.releaser_named => "the worker Queen named to release it".to_owned(),
            None => "its assignee, and Queen named nobody else to release it".to_owned(),
        },
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use swarm_domain::{
        CommitRepositoryState, CommitVerdict, DecisionRequestId, DecisionRequestKind,
        DecisionUrgency, NextMoveOwner, ProviderKind, TaskActivityActor, TaskCommit, TaskState,
        WorkerRole,
    };

    use super::*;

    /// The results cannot differ, because the filter did not change; only the
    /// plan can, so the plan is what this holds. A release line's granted
    /// cards are found from the day's grants, each card by its id. Read the
    /// other way round, every task awaiting release read every decision.
    #[test]
    fn granted_release_cards_are_found_from_their_grants_not_by_reading_every_decision() {
        let store = TaskStore::in_memory().unwrap();
        let connection = store.connection().unwrap();
        let mut statement = connection
            .prepare(concat!(
                "EXPLAIN QUERY PLAN SELECT 1 FROM tasks task WHERE ",
                granted_card_holds_release!("task", "?1"),
            ))
            .unwrap();
        let plan = statement
            .query_map([0], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .join("\n");
        assert!(
            plan.contains("SEARCH granted_card USING INDEX"),
            "each card is looked up by id:\n{plan}"
        );
        assert!(
            !plan.contains("SCAN granted_card"),
            "no pass over every decision:\n{plan}"
        );
    }
    use crate::MessageParty;
    use crate::decisions::NewDecisionRequest;
    use crate::queen_review::tests::{hold, start_review};
    use swarm_domain::QueenReviewCoverage;

    pub(crate) const WORKSPACE: &str = "/workspace/petal";
    /// A fixed clock, so a wait is exactly what the test says it is.
    pub(crate) const PARKED: i64 = 2_000_000_000;
    pub(crate) const MERGED: i64 = PARKED + 600;
    const MERGE_COMMIT: &str = "5c45d04c1a2b3c4d5e6f";

    pub(crate) struct Hive {
        pub(crate) store: TaskStore,
        pub(crate) worker: WorkerId,
        pub(crate) session: WorkerSessionId,
    }

    impl Hive {
        /// A Hive with one worker, whose session is bound.
        pub(crate) fn at(store: TaskStore) -> Self {
            let worker = store
                .create_worker("Petal", ProviderKind::ClaudeCode, WORKSPACE, false, 1)
                .unwrap();
            let session = WorkerSessionId::new();
            store.bind_worker_session(worker.id, session).unwrap();
            Self {
                store,
                worker: worker.id,
                session,
            }
        }
    }

    pub(crate) fn hive() -> Hive {
        Hive::at(TaskStore::in_memory().unwrap())
    }

    pub(crate) fn another_worker(
        hive: &Hive,
        name: &str,
        workspace: &str,
    ) -> (WorkerId, WorkerSessionId) {
        let worker = hive
            .store
            .create_worker(name, ProviderKind::ClaudeCode, workspace, false, 2)
            .unwrap();
        let session = WorkerSessionId::new();
        hive.store.bind_worker_session(worker.id, session).unwrap();
        (worker.id, session)
    }

    /// Reviewed work by the worker on `session`, whose workspace the task
    /// takes when it is assigned.
    fn reviewed_task_by(hive: &Hive, session: WorkerSessionId, title: &str) -> TaskId {
        let task = hive.store.create_task(title, WORKSPACE).unwrap();
        hive.store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        let task = hive.store.assign_task(task.id, session).unwrap();
        let workspace = task.workspace.as_str();
        hive.store
            .transition_task(task.id, TaskState::Active)
            .unwrap();
        hive.store
            .transition_task(task.id, TaskState::Review)
            .unwrap();
        hive.store
            .record_task_commits(
                task.id,
                workspace,
                CommitRepositoryState::Read,
                &[TaskCommit {
                    sha: format!("{:0>12}", title.len()),
                    verdict: CommitVerdict::Present,
                    subject: title.to_owned(),
                    changed_paths: vec!["src/lib.rs".to_owned()],
                    found_in: None,
                    on_default_branch: Some(true),
                }],
                PARKED,
            )
            .unwrap();
        task.id
    }

    pub(crate) fn reviewed_task(hive: &Hive, title: &str) -> TaskId {
        reviewed_task_by(hive, hive.session, title)
    }

    /// Moves the most recent state change of a task to a fixed time.
    fn at(hive: &Hive, task: TaskId, time: i64) {
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET occurred_at = ?2 WHERE sequence = (
                     SELECT MAX(sequence) FROM task_activity
                     WHERE task_id = ?1 AND kind = 'state_changed')",
                params![task.to_string(), time],
            )
            .unwrap();
    }

    pub(crate) fn park(hive: &Hive, title: &str, parked_at: i64) -> TaskId {
        park_by(hive, hive.session, title, parked_at)
    }

    pub(crate) fn park_by(
        hive: &Hive,
        session: WorkerSessionId,
        title: &str,
        parked_at: i64,
    ) -> TaskId {
        let task = reviewed_task_by(hive, session, title);
        hive.store
            .transition_task(task, TaskState::AwaitingRelease)
            .unwrap();
        at(hive, task, parked_at);
        task
    }

    pub(crate) fn record_merge(hive: &Hive, task: TaskId, merged_at: i64, now: i64) {
        let read = hive
            .store
            .release_wait_reads(now)
            .unwrap()
            .into_iter()
            .find(|read| read.task_id == task)
            .expect("the stay is read");
        hive.store
            .record_release_waits(
                &[(
                    read,
                    ReleaseWaitMerge::Merged {
                        merged_at,
                        merge_commit: MERGE_COMMIT.to_owned(),
                        served_by: None,
                    },
                )],
                now,
            )
            .unwrap();
    }

    pub(crate) fn waits_on(hive: &Hive, waiting: TaskId, prerequisite: TaskId) {
        hive.store
            .add_task_prerequisite(
                waiting,
                prerequisite,
                "it builds on this",
                &TaskActivityActor::operator(),
                PARKED,
            )
            .unwrap();
    }

    pub(crate) fn swarm_messages(hive: &Hive, task: TaskId) -> Vec<crate::TaskMessage> {
        hive.store
            .task_messages(task)
            .unwrap()
            .into_iter()
            .filter(|message| message.sender == MessageParty::Swarm)
            .collect()
    }

    pub(crate) fn raise_all(hive: &Hive, now: i64) -> Vec<MergedWorkWaitingRaise> {
        hive.store
            .merged_work_waiting_candidates(now)
            .unwrap()
            .iter()
            .map(|candidate| {
                hive.store
                    .record_merged_work_waiting_attention(candidate, now)
                    .unwrap()
            })
            .collect()
    }

    /// A card on the task for the operator: an ordinary decision, which no
    /// Queen grant can answer.
    fn operator_card(hive: &Hive, task: TaskId, title: &str) -> DecisionRequestId {
        let actions = vec!["release".to_owned(), "hold".to_owned()];
        hive.store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: hive.worker,
                task_id: Some(task),
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title,
                summary: "The production step needs your yes.",
                reason: "It migrates production.",
                risk: "A migration is hard to undo.",
                evidence: "Staging ran it.",
                suggested_action: "release",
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

    /// Filing a card moves the task's revision, which clears its row on its
    /// own. Putting the revision back shows what the card alone does, as for
    /// a card that becomes the operator's when Queen hands it on.
    fn put_back_row_revision(hive: &Hive, task: TaskId) {
        let connection = hive.store.connection().unwrap();
        let revision: i64 = connection
            .query_row(
                "SELECT evidence_revision FROM coordinator_actions
                 WHERE kind = 'merged_work_waiting_attention' AND task_id = ?1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        connection
            .execute(
                "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
                params![task.to_string(), revision],
            )
            .unwrap();
    }

    /// The operator answers the card, at a fixed time.
    fn answer(hive: &Hive, card: DecisionRequestId, time: i64) {
        hive.store
            .resolve_decision_request(card, "release", "", "inbox_action")
            .unwrap();
        answered_at(hive, card, time);
    }

    /// Moves the card's answer to a fixed time, changing nothing else.
    fn answered_at(hive: &Hive, card: DecisionRequestId, time: i64) {
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE decision_requests SET resolved_at = ?2 WHERE id = ?1",
                params![card.to_string(), time],
            )
            .unwrap();
    }

    pub(crate) fn waiting_rows(hive: &Hive, now: i64) -> Vec<crate::CoordinatorAttention> {
        hive.store
            .current_coordinator_attention(now)
            .unwrap()
            .into_iter()
            .filter(|row| row.kind == "merged_work_waiting_attention")
            .collect()
    }

    #[test]
    fn a_stay_is_read_while_it_lasts_and_once_more_after_it_ends() {
        let hive = hive();
        let task = park(&hive, "Ship the fix", PARKED);
        let reads = hive.store.release_wait_reads(PARKED + 60).unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].left_at, None);
        assert_eq!(reads[0].parked_at, PARKED);
        assert_eq!(reads[0].commits, vec!["000000000012".to_owned()]);
        record_merge(&hive, task, MERGED, PARKED + 60);
        assert_eq!(
            hive.store.release_wait_reads(PARKED + 120).unwrap().len(),
            1,
            "a live stay is read on every sweep"
        );

        hive.store.transition_task(task, TaskState::Active).unwrap();
        at(&hive, task, PARKED + 900);
        let reads = hive.store.release_wait_reads(PARKED + 1_000).unwrap();
        assert_eq!(reads.len(), 1, "its last read came before it ended");
        assert_eq!(reads[0].left_at, Some(PARKED + 900));
        hive.store
            .record_release_waits(
                &[(reads[0].clone(), ReleaseWaitMerge::NotMerged)],
                PARKED + 1_000,
            )
            .unwrap();
        assert!(
            hive.store
                .release_wait_reads(PARKED + 1_100)
                .unwrap()
                .is_empty(),
            "an ended stay read after it ended is final"
        );
        let left: Option<i64> = hive
            .store
            .connection()
            .unwrap()
            .query_row("SELECT left_at FROM release_waits", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, Some(PARKED + 900));
    }

    #[test]
    fn a_stay_released_between_the_read_and_the_write_is_still_closed() {
        let hive = hive();
        let task = park(&hive, "Ship the fix", PARKED);
        let read = hive
            .store
            .release_wait_reads(PARKED + 60)
            .unwrap()
            .remove(0);
        hive.store.transition_task(task, TaskState::Active).unwrap();
        at(&hive, task, PARKED + 90);
        hive.store
            .record_release_waits(
                &[(
                    read,
                    ReleaseWaitMerge::Merged {
                        merged_at: MERGED,
                        merge_commit: MERGE_COMMIT.to_owned(),
                        served_by: None,
                    },
                )],
                PARKED + 60,
            )
            .unwrap();
        let left: Option<i64> = hive
            .store
            .connection()
            .unwrap()
            .query_row("SELECT left_at FROM release_waits", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            left,
            Some(PARKED + 90),
            "the end comes from the trail, not the read"
        );
    }

    #[test]
    fn stays_that_ended_before_the_window_are_dropped() {
        let hive = hive();
        let task = park(&hive, "Ship the fix", PARKED);
        record_merge(&hive, task, MERGED, PARKED + 60);
        hive.store.transition_task(task, TaskState::Active).unwrap();
        at(&hive, task, PARKED + 900);
        hive.store
            .record_release_waits(&[], PARKED + 900 + RELEASE_WAIT_WINDOW_SECONDS + 1)
            .unwrap();
        let rows: i64 = hive
            .store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM release_waits", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn work_others_wait_on_is_named_thirty_minutes_after_its_merge_and_not_before() {
        let hive = hive();
        let task = park(&hive, "Ship the fix", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);

        assert!(
            hive.store
                .merged_work_waiting_candidates(MERGED + 29 * 60)
                .unwrap()
                .is_empty(),
            "the clock runs from the merge, not from the park ten minutes earlier"
        );
        let now = MERGED + 31 * 60;
        let raised = raise_all(&hive, now);
        assert_eq!(
            raised,
            vec![MergedWorkWaitingRaise {
                raised: true,
                reminded: true,
                reminder_deferred: false,
            }]
        );
        let rows = waiting_rows(&hive, now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].task_id, Some(task));
        assert_eq!(rows[0].worker_id, hive.worker);
        assert!(
            rows[0].reason.contains("unfinished work waits on it"),
            "{}",
            rows[0].reason
        );
        assert!(
            rows[0].reason.contains(&waiting.id.to_string()),
            "{}",
            rows[0].reason
        );
        assert!(
            rows[0].reason.contains("5c45d04c1a2b"),
            "{}",
            rows[0].reason
        );
        assert!(rows[0].reason.contains("Swarm has not told the operator"));

        let reminders = swarm_messages(&hive, task);
        assert_eq!(reminders.len(), 1);
        assert_eq!(reminders[0].recipient, MessageParty::Worker);
        assert_eq!(
            reminders[0].recipient_worker_id,
            Some(hive.worker.to_string())
        );
        assert!(reminders[0].body.contains("authorises nothing"));

        assert!(
            raise_all(&hive, now + 600)
                .iter()
                .all(|raise| !raise.raised && !raise.reminded),
            "a second pass raises nothing"
        );
        assert_eq!(
            swarm_messages(&hive, task).len(),
            1,
            "one reminder per stay"
        );
    }

    #[test]
    fn merged_work_nothing_waits_on_is_named_only_past_the_slow_tail() {
        let hive = hive();
        let task = park(&hive, "Ship the fix", PARKED);
        record_merge(&hive, task, MERGED, MERGED + 60);
        assert!(
            hive.store
                .merged_work_waiting_candidates(MERGED + 23 * 3_600)
                .unwrap()
                .is_empty(),
            "an unmeasured repository waits a day"
        );
        let candidates = hive
            .store
            .merged_work_waiting_candidates(MERGED + 24 * 3_600 + 1)
            .unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].trigger, ReleaseWaitTrigger::SlowTail);
        assert!(!candidates[0].slow_tail_measured);
    }

    #[test]
    fn a_pending_operator_card_holds_the_row_and_the_reminder() {
        let hive = hive();
        let task = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        operator_card(&hive, task, "Run the production migration?");

        let now = MERGED + 2 * 86_400;
        assert!(
            hive.store
                .merged_work_waiting_candidates(now)
                .unwrap()
                .is_empty(),
            "the operator already has it in Needs you"
        );
        assert!(raise_all(&hive, now).is_empty());
        assert!(waiting_rows(&hive, now).is_empty());
        assert!(
            swarm_messages(&hive, task).is_empty(),
            "the releaser cannot release before the operator answers"
        );
    }

    #[test]
    fn a_row_raised_before_the_operator_card_is_filed_clears_when_it_is() {
        let hive = hive();
        let task = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let now = MERGED + 31 * 60;
        raise_all(&hive, now);
        assert_eq!(waiting_rows(&hive, now).len(), 1);
        assert!(
            waiting_rows(&hive, now)[0]
                .reason
                .contains("nothing about it is in the operator's Needs you"),
            "{}",
            waiting_rows(&hive, now)[0].reason
        );

        let card = operator_card(&hive, task, "Run the production migration?");
        put_back_row_revision(&hive, task);
        assert!(
            waiting_rows(&hive, now).is_empty(),
            "the row clears once the operator has the card"
        );

        answer(&hive, card, now + 60);
        assert!(
            waiting_rows(&hive, now + 120).is_empty(),
            "the answer starts the wait again, so the older row is spent"
        );
    }

    /// Measured 2026-12-12: Queen's hold on merged work was refused six times
    /// in two hours, because the task still named the release, while every
    /// finish was incomplete over it (ADR 0278).
    #[test]
    fn merged_work_raised_to_queen_is_hers_and_her_hold_covers_it() {
        let hive = hive();
        let task = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        hive.store
            .transition_task(waiting.id, TaskState::Ready)
            .unwrap();
        hive.store.assign_task(waiting.id, hive.session).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let owner = || hive.store.get_task(task).unwrap().next_move_owner;
        assert_eq!(owner(), NextMoveOwner::Release, "before Swarm raises it");
        raise_all(&hive, MERGED + 31 * 60);
        assert_eq!(owner(), NextMoveOwner::Queen, "raised to her, it is hers");

        let run_id = start_review(&hive.store, 100);
        let coverage = || hive.store.queen_run_review_coverage(&run_id).unwrap();
        assert_eq!(
            coverage(),
            QueenReviewCoverage::Missing {
                task_ids: vec![task]
            }
        );
        assert!(hold(&hive.store, task, &run_id).unwrap().covers_wait);
        assert!(matches!(coverage(), QueenReviewCoverage::Covered { .. }));

        // Moved and parked again, it is the release's, and her hold is spent.
        for state in [
            TaskState::Active,
            TaskState::Review,
            TaskState::AwaitingRelease,
        ] {
            hive.store.transition_task(task, state).unwrap();
        }
        at(&hive, task, MERGED + 3_600);
        assert_eq!(owner(), NextMoveOwner::Release);
    }

    /// Measured 2026-12-12: a row raised at 13:58 outlived the operator's
    /// "Release it" at 13:58, 14:29 and 16:08, because the answer moved
    /// nothing on the task. The next one needs a key of its own, or the pass
    /// after the answer would raise nothing.
    #[test]
    fn the_operators_answer_ends_the_row_and_the_next_wait_raises_a_new_one() {
        let hive = hive();
        let task = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let card = operator_card(&hive, task, "Release it?");
        let first = MERGED + 2 * 3_600;
        answer(&hive, card, first);
        raise_all(&hive, first + 31 * 60);
        assert_eq!(waiting_rows(&hive, first + 31 * 60).len(), 1);

        // The same card answered later stands for a second answer: the task
        // itself does not change, which is what the row outlived.
        let second = first + 3_600;
        answered_at(&hive, card, second);
        assert!(waiting_rows(&hive, second + 60).is_empty(), "answered");
        assert_eq!(
            hive.store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Release,
            "and it is the releaser's again"
        );
        assert!(raise_all(&hive, second + 29 * 60).is_empty());

        let raised = raise_all(&hive, second + 31 * 60);
        assert_eq!(raised.len(), 1);
        assert!(
            raised[0].raised,
            "the wait after the answer has its own row"
        );
        assert!(!raised[0].reminded, "the releaser is reminded once a stay");
        assert_eq!(waiting_rows(&hive, second + 31 * 60).len(), 1);
    }

    /// Partial records of the task in three places, read back through the
    /// next sweep's read, then git's answer that the production one carries
    /// the merge. Only production is read.
    fn serve(hive: &Hive, task: TaskId, deployed_at: i64, now: i64) {
        for (environment, reference) in [
            ("dev (this Hive, development build)", "main 1111aaaa"),
            ("staging slot", "main 2222bbbb"),
            ("production", "main 3333cccc"),
        ] {
            hive.store
                .record_partial_task_deployment(task, environment, reference, deployed_at)
                .unwrap();
        }
        let read = hive
            .store
            .release_wait_reads(now)
            .unwrap()
            .into_iter()
            .find(|read| read.task_id == task)
            .expect("the stay is read");
        assert_eq!(
            read.deployments
                .iter()
                .map(|deployment| deployment.reference.as_str())
                .collect::<Vec<_>>(),
            ["main 3333cccc"],
            "only a record naming production is offered to git"
        );
        let served_by = Some(read.deployments[0].id.clone());
        hive.store
            .record_release_waits(
                &[(
                    read,
                    ReleaseWaitMerge::Merged {
                        merged_at: MERGED,
                        merge_commit: MERGE_COMMIT.to_owned(),
                        served_by,
                    },
                )],
                now,
            )
            .unwrap();
    }

    /// Merged work a production deployment already carries waits for no
    /// release, even when its record is partial: no row and no reminder, and
    /// a row raised before production was found carrying it clears
    /// (ADR 0216).
    #[test]
    fn merged_work_production_already_carries_raises_nothing() {
        let hive = hive();
        let task = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let now = MERGED + 31 * 60;
        raise_all(&hive, now);
        assert_eq!(waiting_rows(&hive, now).len(), 1);

        serve(&hive, task, MERGED + 120, now);
        put_back_row_revision(&hive, task);
        assert!(
            waiting_rows(&hive, now).is_empty(),
            "the row clears once production carries the merge"
        );
        assert!(
            hive.store
                .merged_work_waiting_candidates(now + 60)
                .unwrap()
                .is_empty(),
            "and nothing is raised or reminded again"
        );
    }

    /// Work production already carries waits for no release, so naming what
    /// is left is Queen's move at once, and a stay behind it is not held by
    /// it (ADR 0266). The operator's card still holds it.
    #[test]
    fn work_production_already_carries_is_queens_at_once_and_heads_no_queue() {
        let hive = hive();
        let now: i64 = hive
            .store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap();
        let hour = 3_600;
        let served = park(&hive, "In production, a look is left", now - 30 * hour);
        let behind = park(&hive, "Parked after it", now - 26 * hour);
        let fresh = park(&hive, "Just shipped, a load is left", now - hour);
        let owner = |task: TaskId| hive.store.get_task(task).unwrap().next_move_owner;
        let actionable = || {
            crate::queen_conductor::actionable_count(&hive.store.connection().unwrap(), now)
                .unwrap()
        };
        assert_eq!(owner(behind), NextMoveOwner::Release, "the premise");
        assert_eq!(owner(fresh), NextMoveOwner::Release, "the premise");
        let before = actionable();

        serve(&hive, served, now - 2 * hour, now);
        serve(&hive, fresh, now - 60, now);
        assert_eq!(owner(served), NextMoveOwner::Queen);
        assert_eq!(owner(fresh), NextMoveOwner::Queen, "no day to wait out");
        assert_eq!(
            owner(behind),
            NextMoveOwner::Queen,
            "it heads the queue now"
        );
        assert_eq!(actionable(), before + 2, "her wake sees the same stays");

        operator_card(&hive, fresh, "Turn it on for everyone");
        assert_eq!(owner(fresh), NextMoveOwner::Release, "the card holds it");
    }

    /// The same stay read again without a serving record waits again: what
    /// git says on each sweep is what holds.
    #[test]
    fn merged_work_production_does_not_carry_still_raises_its_row() {
        let hive = hive();
        let task = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        serve(&hive, task, MERGED + 120, MERGED + 120);
        let now = MERGED + 31 * 60;
        assert!(raise_all(&hive, now).is_empty());

        // The next read finds no record carrying the merge.
        record_merge(&hive, task, MERGED, now);
        let raised = raise_all(&hive, now + 60);
        assert_eq!(raised.len(), 1);
        assert!(raised[0].raised);
    }

    #[test]
    fn a_row_the_operators_card_hides_does_not_hold_its_repository() {
        let hive = hive();
        let held = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, held);
        record_merge(&hive, held, MERGED, MERGED + 60);
        let now = MERGED + 31 * 60;
        raise_all(&hive, now);
        assert_eq!(waiting_rows(&hive, now).len(), 1);

        let other = park(&hive, "Fix the button", PARKED);
        let waiting_other = hive
            .store
            .create_task("Needs the button", WORKSPACE)
            .unwrap();
        waits_on(&hive, waiting_other.id, other);
        record_merge(&hive, other, MERGED, now);
        operator_card(&hive, held, "Run the production migration?");
        put_back_row_revision(&hive, held);

        raise_all(&hive, now + 60);
        let rows = waiting_rows(&hive, now + 60);
        assert_eq!(
            rows.len(),
            1,
            "the hidden row must not keep the repository's row from other merged work"
        );
        assert_eq!(rows[0].task_id, Some(other));
    }

    #[test]
    fn a_withdrawn_card_starts_the_wait_again() {
        let hive = hive();
        let task = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let card = operator_card(&hive, task, "Run the production migration?");
        let withdrawn = MERGED + 2 * 3_600;
        hive.store
            .withdraw_decision_request(card, hive.worker, "Not needed after all.")
            .unwrap();
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE decision_requests SET withdrawn_at = ?2 WHERE id = ?1",
                params![card.to_string(), withdrawn],
            )
            .unwrap();

        assert!(
            hive.store
                .merged_work_waiting_candidates(withdrawn + 29 * 60)
                .unwrap()
                .is_empty(),
            "the card held the release until it was withdrawn"
        );
        let candidates = hive
            .store
            .merged_work_waiting_candidates(withdrawn + 31 * 60)
            .unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].waited_seconds, 31 * 60);
    }

    #[test]
    fn the_wait_starts_again_when_the_operator_answers_the_card() {
        let hive = hive();
        let task = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let card = operator_card(&hive, task, "Run the production migration?");
        let answered = MERGED + 2 * 3_600;
        answer(&hive, card, answered);

        assert!(
            hive.store
                .merged_work_waiting_candidates(answered + 29 * 60)
                .unwrap()
                .is_empty(),
            "the release has been back with its releaser for 29 minutes, not two and a half hours"
        );
        let candidates = hive
            .store
            .merged_work_waiting_candidates(answered + 31 * 60)
            .unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].trigger, ReleaseWaitTrigger::HoldingOthers);
        assert_eq!(candidates[0].waited_seconds, 31 * 60);
    }

    #[test]
    fn queens_grant_does_not_start_the_wait_again() {
        let hive = hive();
        let task = park(&hive, "Migrate production", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let card = operator_card(&hive, task, "Run the production migration?");
        answer(&hive, card, MERGED + 2 * 3_600);
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE decision_requests SET granted_by_queen = ?2 WHERE id = ?1",
                params![card.to_string(), hive.worker.to_string()],
            )
            .unwrap();

        let candidates = hive
            .store
            .merged_work_waiting_candidates(MERGED + 2 * 3_600 + 60)
            .unwrap();
        assert_eq!(
            candidates.len(),
            1,
            "Queen granting her own card is Queen's turn, not the operator's"
        );
        assert_eq!(candidates[0].waited_seconds, 2 * 3_600 + 60);
    }

    #[test]
    fn merged_work_on_the_operators_card_is_named_on_its_repository_row() {
        let hive = hive();
        let held = park(&hive, "Migrate production", PARKED);
        record_merge(&hive, held, MERGED, MERGED + 60);
        operator_card(&hive, held, "Run the production migration?");
        let ready = park(&hive, "Fix the button", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, ready);
        record_merge(&hive, ready, MERGED, MERGED + 60);

        let now = MERGED + 31 * 60;
        let candidates = hive.store.merged_work_waiting_candidates(now).unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].task_id, ready);
        assert_eq!(candidates[0].held_for_operator, vec![held]);
        raise_all(&hive, now);
        let rows = waiting_rows(&hive, now);
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0].reason.contains(&format!(
                "waiting on the operator's pending card: {held}. A release here carries them too."
            )),
            "{}",
            rows[0].reason
        );
    }

    #[test]
    fn a_measured_wait_counts_from_the_operators_answer() {
        let hive = hive();
        // Twenty ended stays, each merged ten hours before it was released
        // but held on the operator's card until 1..=20 minutes before that.
        let earlier = (1..=20_i64)
            .map(|minutes| {
                let task = hive.store.create_task("Earlier", WORKSPACE).unwrap();
                let card = operator_card(&hive, task.id, &format!("Earlier {minutes}"));
                (minutes, task, card)
            })
            .collect::<Vec<_>>();
        let merged = PARKED - 86_400;
        let left = merged + 10 * 3_600;
        for (minutes, task, card) in earlier {
            answer(&hive, card, left - minutes * 60);
            hive.store
                .connection()
                .unwrap()
                .execute(
                    "INSERT INTO release_waits (task_id, parked_sequence, parked_at, workspace,
                         merged_at, merge_commit, left_at, read_at)
                     VALUES (?1, ?2, ?3, ?4, ?3, 'abcdef1234', ?5, ?5)",
                    params![task.id.to_string(), minutes, merged, WORKSPACE, left],
                )
                .unwrap();
        }
        let task = park(&hive, "Ship the fix", PARKED);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let candidates = hive
            .store
            .merged_work_waiting_candidates(MERGED + 18 * 60 + 1)
            .unwrap();
        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].slow_tail_measured);
        assert_eq!(
            candidates[0].slow_tail_seconds,
            18 * 60,
            "the hours on the operator's card are not the releaser's wait"
        );
    }

    #[test]
    fn a_measured_repository_uses_its_own_ninetieth_percentile() {
        let hive = hive();
        // Twenty ended stays that waited 1..=20 minutes after their merge.
        let earlier = (1..=20_i64)
            .map(|minutes| {
                (
                    minutes,
                    hive.store.create_task("Earlier", WORKSPACE).unwrap(),
                )
            })
            .collect::<Vec<_>>();
        {
            let connection = hive.store.connection().unwrap();
            for (minutes, task) in earlier {
                connection
                    .execute(
                        "INSERT INTO release_waits (task_id, parked_sequence, parked_at, workspace,
                             merged_at, merge_commit, left_at, read_at)
                         VALUES (?1, ?2, ?3, ?4, ?3, 'abcdef1234', ?5, ?5)",
                        params![
                            task.id.to_string(),
                            minutes,
                            PARKED - 86_400,
                            WORKSPACE,
                            PARKED - 86_400 + minutes * 60,
                        ],
                    )
                    .unwrap();
            }
        }
        let task = park(&hive, "Ship the fix", PARKED);
        record_merge(&hive, task, MERGED, MERGED + 60);
        assert!(
            hive.store
                .merged_work_waiting_candidates(MERGED + 18 * 60)
                .unwrap()
                .is_empty(),
            "18 minutes is this repository's 90th percentile, not past it"
        );
        let candidates = hive
            .store
            .merged_work_waiting_candidates(MERGED + 18 * 60 + 1)
            .unwrap();
        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].slow_tail_measured);
        assert_eq!(candidates[0].slow_tail_seconds, 18 * 60);
    }

    #[test]
    fn one_row_per_workspace_names_the_longest_wait_and_the_others() {
        let hive = hive();
        let first = park(&hive, "First", PARKED);
        let second = park(&hive, "Second fix", PARKED + 60);
        let (_, other_session) = another_worker(&hive, "Wren", "/workspace/other");
        let elsewhere = park_by(&hive, other_session, "Elsewhere", PARKED);
        for task in [first, second, elsewhere] {
            let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
            waits_on(&hive, waiting.id, task);
        }
        record_merge(&hive, second, MERGED, MERGED + 60);
        record_merge(&hive, first, MERGED + 300, MERGED + 360);
        record_merge(&hive, elsewhere, MERGED, MERGED + 60);
        let now = MERGED + 3_600;
        let candidates = hive.store.merged_work_waiting_candidates(now).unwrap();
        assert_eq!(candidates.len(), 2, "one per workspace: {candidates:?}");
        let here = candidates
            .iter()
            .find(|candidate| candidate.workspace == WORKSPACE)
            .unwrap();
        assert_eq!(
            here.task_id, second,
            "merged earlier, so it has waited longer"
        );
        assert_eq!(here.also_waiting, vec![first]);
        raise_all(&hive, now);
        assert_eq!(waiting_rows(&hive, now).len(), 2);
        assert!(
            hive.store
                .merged_work_waiting_candidates(now + 60)
                .unwrap()
                .is_empty(),
            "a workspace with a row is not raised again"
        );
        assert!(
            swarm_messages(&hive, first).is_empty(),
            "one reminder per release line"
        );
    }

    #[test]
    fn the_release_clears_the_row_and_cancels_a_reminder_still_queued() {
        let hive = hive();
        let task = park(&hive, "Ship the fix", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let now = MERGED + 3_600;
        raise_all(&hive, now);
        assert_eq!(waiting_rows(&hive, now).len(), 1);

        hive.store.transition_task(task, TaskState::Active).unwrap();
        assert!(
            waiting_rows(&hive, now).is_empty(),
            "leaving Awaiting release clears it"
        );
        hive.store.claim_task_messages(now + 1).unwrap();
        let reminder = &swarm_messages(&hive, task)[0];
        let state: String = hive
            .store
            .connection()
            .unwrap()
            .query_row(
                "SELECT state FROM task_message_deliveries WHERE message_id = ?1",
                [&reminder.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "cancelled", "its reason passed before it arrived");
    }

    #[test]
    fn a_reminder_is_not_a_message_that_holds_settlement() {
        let hive = hive();
        let task = park(&hive, "Ship the fix", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        raise_all(&hive, MERGED + 3_600);
        let owed: bool = hive
            .store
            .connection()
            .unwrap()
            .query_row(
                concat!(
                    "SELECT EXISTS(SELECT 1 FROM tasks task WHERE task.id = ?1 AND ",
                    crate::message_delivery::message_owed_to_assignee!(),
                    ")"
                ),
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!owed);
    }

    #[test]
    fn a_full_message_queue_defers_the_reminder_and_the_next_pass_sends_it_once() {
        let hive = hive();
        let task = park(&hive, "Ship the fix", PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);
        let filler = hive.store.create_task("Busy", WORKSPACE).unwrap();
        // The whole queue, written at once: sending 4,096 one by one counts
        // the queue 4,096 times.
        hive.store
            .connection()
            .unwrap()
            .execute_batch(&format!(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {limit})
                 INSERT INTO task_messages (id, task_id, sender, recipient, recipient_worker_id, body)
                     SELECT 'filler-' || i, '{task}', 'queen', 'worker', '{worker}', 'question'
                     FROM n;
                 INSERT INTO task_message_deliveries (message_id, state, updated_at)
                     SELECT id, 'queued', 0 FROM task_messages WHERE id LIKE 'filler-%';",
                limit = crate::TASK_MESSAGE_QUEUE_LIMIT,
                task = filler.id,
                worker = hive.worker,
            ))
            .unwrap();
        let queued = ["filler-1".to_owned()];
        let now = MERGED + 3_600;
        assert_eq!(
            raise_all(&hive, now),
            vec![MergedWorkWaitingRaise {
                raised: true,
                reminded: false,
                reminder_deferred: true,
            }]
        );
        assert_eq!(waiting_rows(&hive, now).len(), 1, "Queen is told anyway");
        assert!(swarm_messages(&hive, task).is_empty());

        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_message_deliveries SET state = 'delivered' WHERE message_id = ?1",
                [&queued[0]],
            )
            .unwrap();
        let retried = raise_all(&hive, now + 60);
        assert_eq!(
            retried,
            vec![MergedWorkWaitingRaise {
                raised: false,
                reminded: true,
                reminder_deferred: false,
            }]
        );
        raise_all(&hive, now + 120);
        assert_eq!(swarm_messages(&hive, task).len(), 1);
    }

    #[test]
    fn a_reopened_store_raises_nothing_twice() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hive.db");
        let task;
        {
            let store = TaskStore::open(&path).unwrap();
            let worker = store
                .create_worker("Petal", ProviderKind::ClaudeCode, WORKSPACE, false, 1)
                .unwrap();
            let session = WorkerSessionId::new();
            store.bind_worker_session(worker.id, session).unwrap();
            let hive = Hive {
                store,
                worker: worker.id,
                session,
            };
            task = park(&hive, "Ship the fix", PARKED);
            let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
            waits_on(&hive, waiting.id, task);
            record_merge(&hive, task, MERGED, MERGED + 60);
            raise_all(&hive, MERGED + 3_600);
        }
        let store = TaskStore::open(&path).unwrap();
        for candidate in store
            .merged_work_waiting_candidates(MERGED + 3_700)
            .unwrap()
        {
            let raise = store
                .record_merged_work_waiting_attention(&candidate, MERGED + 3_700)
                .unwrap();
            assert!(!raise.raised && !raise.reminded);
        }
        let reminders = store
            .task_messages(task)
            .unwrap()
            .into_iter()
            .filter(|message| message.sender == MessageParty::Swarm)
            .count();
        assert_eq!(reminders, 1);
    }

    fn queen_tells(
        hive: &Hive,
        task: TaskId,
        worker: WorkerId,
        now: i64,
    ) -> Result<crate::TaskMessage, TaskStoreError> {
        hive.store.send_queen_worker_message(
            task,
            worker,
            swarm_domain::WorkerMessagePurpose::AssignedTask,
            "The tag build is green.",
            None,
            now,
        )
    }

    #[test]
    fn queen_names_the_releaser_who_is_reminded_past_their_active_work_and_may_answer() {
        let hive = hive();
        let (releaser, releaser_session) = another_worker(&hive, "Lark", WORKSPACE);
        let task = reviewed_task(&hive, "Ship the fix");
        hive.store
            .transition_task_parking(
                task,
                TaskState::AwaitingRelease,
                "Lark releases this line",
                crate::Parking {
                    releaser: Some(releaser),
                    ships_after: None,
                },
                &TaskActivityActor::system(),
            )
            .unwrap();
        at(&hive, task, PARKED);
        // The releaser is busy on work of its own.
        let own = hive
            .store
            .create_task("Lark's own work", WORKSPACE)
            .unwrap();
        hive.store
            .transition_task(own.id, TaskState::Ready)
            .unwrap();
        hive.store.assign_task(own.id, releaser_session).unwrap();
        hive.store
            .transition_task(own.id, TaskState::Active)
            .unwrap();
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);

        let now = MERGED + 3_600;
        raise_all(&hive, now);
        let rows = waiting_rows(&hive, now);
        assert_eq!(rows[0].worker_id, releaser);
        assert!(
            rows[0].reason.contains("Lark (you named them)"),
            "{}",
            rows[0].reason
        );
        let reminder = &swarm_messages(&hive, task)[0];
        assert_eq!(reminder.recipient_worker_id, Some(releaser.to_string()));
        assert!(
            hive.store
                .pending_task_message_dispatches()
                .unwrap()
                .iter()
                .any(|dispatch| dispatch.message_id == reminder.id
                    && dispatch.sender_name == "Swarm"),
            "not held behind the releaser's own Active task, and signed Swarm"
        );
        hive.store
            .message_queen_from_worker(task, releaser, "It waits on the tag build.", None, now)
            .expect("the named releaser may tell Queen what it waits on");

        hive.store.transition_task(task, TaskState::Active).unwrap();
        assert!(
            hive.store
                .message_queen_from_worker(task, releaser, "Still waiting.", None, now)
                .is_err(),
            "the name lasts one stay"
        );
        let named: i64 = hive
            .store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM task_releasers", [], |row| row.get(0))
            .unwrap();
        assert_eq!(named, 0);
    }

    /// Queen's answer reaches the releaser she named past their own Active task
    /// (ADR 0180), for that stay only and as a plain message.
    #[test]
    fn queen_answers_the_releaser_she_named_for_that_stay_in_plain_messages() {
        let hive = hive();
        let (releaser, releaser_session) = another_worker(&hive, "Lark", WORKSPACE);
        let task = reviewed_task(&hive, "Ship the fix");
        hive.store
            .transition_task_parking(
                task,
                TaskState::AwaitingRelease,
                "Lark releases this line",
                crate::Parking {
                    releaser: Some(releaser),
                    ships_after: None,
                },
                &TaskActivityActor::system(),
            )
            .unwrap();
        let own = hive
            .store
            .create_task("Lark's own work", WORKSPACE)
            .unwrap();
        hive.store
            .transition_task(own.id, TaskState::Ready)
            .unwrap();
        hive.store.assign_task(own.id, releaser_session).unwrap();
        hive.store
            .transition_task(own.id, TaskState::Active)
            .unwrap();
        let now = MERGED + 3_600;

        let answer = queen_tells(&hive, task, releaser, now)
            .expect("Queen may answer the releaser she named");
        assert!(answer.held_behind.is_none(), "{:?}", answer.held_behind);
        assert!(
            hive.store
                .pending_task_message_dispatches()
                .unwrap()
                .iter()
                .any(|dispatch| dispatch.message_id == answer.id),
            "her answer is not held behind the releaser's own Active task"
        );
        let (bystander, _) = another_worker(&hive, "Wren", WORKSPACE);
        assert!(matches!(
            queen_tells(&hive, task, bystander, now),
            Err(TaskStoreError::QueenMessageRecipientNotAssigned)
        ));
        // A name lets nobody but the task's own worker run a release command.
        hive.store.set_queen_grants(true, now).unwrap();
        let go = hive.store.send_queen_go(
            task,
            releaser,
            "Go.",
            "gh workflow run deploy.yml --ref main",
            now,
        );
        assert!(
            matches!(go, Err(TaskStoreError::GoCommandRefused { .. })),
            "{go:?}"
        );

        hive.store.transition_task(task, TaskState::Active).unwrap();
        assert!(
            matches!(
                queen_tells(&hive, task, releaser, now),
                Err(TaskStoreError::QueenMessageRecipientNotAssigned)
            ),
            "she reaches the releaser for that stay only"
        );
    }

    /// A spare worker's release goes to its repository's main worker, whom
    /// Swarm wakes (ADR 0252): the row names the main worker and says why,
    /// the reminder is the main worker's, and the main worker may tell Queen
    /// what the release waits on.
    #[test]
    fn a_spare_workers_release_is_reminded_to_the_main_worker_who_may_answer() {
        let hive = hive();
        let (spare, spare_session) = another_worker(&hive, "Petal 2", WORKSPACE);
        for worker in [hive.worker, spare] {
            hive.store
                .set_worker_repository(worker, Some("petal"))
                .unwrap();
        }
        let task = reviewed_task_by(&hive, spare_session, "Ship the fix");
        hive.store
            .transition_task(task, TaskState::AwaitingRelease)
            .unwrap();
        at(&hive, task, PARKED);
        let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
        waits_on(&hive, waiting.id, task);
        record_merge(&hive, task, MERGED, MERGED + 60);

        let now = MERGED + 3_600;
        raise_all(&hive, now);
        let rows = waiting_rows(&hive, now);
        assert_eq!(rows[0].worker_id, hive.worker);
        assert!(
            rows[0].reason.contains(
                "Releases it: Petal (the main worker here, in place of Petal 2, a spare worker)."
            ),
            "{}",
            rows[0].reason
        );
        let reminder = &swarm_messages(&hive, task)[0];
        assert_eq!(reminder.recipient_worker_id, Some(hive.worker.to_string()));
        assert!(
            reminder
                .body
                .contains("releasing it in place of Petal 2, a spare worker"),
            "{}",
            reminder.body
        );
        hive.store
            .message_queen_from_worker(task, hive.worker, "It waits on the tag build.", None, now)
            .expect("the main worker releasing it may tell Queen what it waits on");

        hive.store.transition_task(task, TaskState::Active).unwrap();
        assert!(
            hive.store
                .message_queen_from_worker(task, hive.worker, "Still waiting.", None, now)
                .is_err(),
            "only while the stay lasts"
        );
    }

    /// A spare worker's release card, filed on one of its merged tasks and
    /// granted to it, at `granted_at`. `None` refuses it instead.
    pub(crate) fn release_card_by(
        hive: &Hive,
        worker: WorkerId,
        task: TaskId,
        granted_at: Option<i64>,
    ) -> DecisionRequestId {
        let card = hive
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker,
                task_id: Some(task),
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Release main",
                summary: "One release of the merged work.",
                reason: "It deploys production.",
                risk: "",
                evidence: "",
                suggested_action: "",
                allowed_actions: &[],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: Some(GRANTED_RELEASE),
                requested_script: None,
            })
            .unwrap()
            .id;
        let Some(granted_at) = granted_at else {
            hive.store
                .resolve_decision_request(
                    card,
                    crate::decisions::OPERATOR_DISMISS_ACTION,
                    "Not now.",
                    "inbox",
                )
                .unwrap();
            return card;
        };
        hive.store
            .resolve_decision_request(card, crate::GRANT_COMMAND_ACTION, "", "inbox")
            .unwrap();
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE decision_command_grants SET created_at = ?2 WHERE decision_id = ?1",
                params![card.to_string(), granted_at],
            )
            .unwrap();
        card
    }

    const GRANTED_RELEASE: &str = "bash scripts/release.sh --sha 5c45d04c";

    /// The card's command started, Swarm saw the run end, and its worker
    /// wrote on the card's task after it started (ADR 0296).
    pub(crate) fn run_and_read_back(hive: &Hive, worker: WorkerId, card: DecisionRequestId) {
        let grant = hive
            .store
            .live_command_grant(worker, GRANTED_RELEASE)
            .unwrap()
            .expect("the grant can run");
        assert!(hive.store.spend_command_grant(&grant.source).unwrap());
        let connection = hive.store.connection().unwrap();
        connection
            .execute(
                "UPDATE decision_command_grants SET consumed_at = consumed_at - 60
                 WHERE decision_id = ?1",
                [card.to_string()],
            )
            .unwrap();
        let (task, started): (String, i64) = connection
            .query_row(
                "SELECT task_id, consumed_at FROM decision_command_grants WHERE decision_id = ?1",
                [card.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        drop(connection);
        assert!(hive.store.settle_command_run(card, started + 5).unwrap());
        hive.store
            .record_task_note(
                TaskId::from_str(&task).unwrap(),
                worker,
                "The release ran; production does not serve it yet.",
            )
            .unwrap();
    }

    /// ADR 0331: a spare worker's granted release card that can still run is
    /// the release in hand. The main worker, who releases a spare's work (ADR
    /// 0252), is reminded of neither merged task, and Queen is not asked.
    /// A refused card holds nothing, a grant a day old holds nothing, and
    /// once the card has run and been read back the reminder goes out.
    #[test]
    fn a_granted_release_card_that_can_still_run_holds_the_spares_whole_release_line() {
        let hive = hive();
        let (spare, spare_session) = another_worker(&hive, "Petal 2", WORKSPACE);
        for worker in [hive.worker, spare] {
            hive.store
                .set_worker_repository(worker, Some("petal"))
                .unwrap();
        }
        let carded = park_by(&hive, spare_session, "Ship the callback", PARKED);
        let sibling = park_by(&hive, spare_session, "Ship the writes", PARKED);
        for task in [carded, sibling] {
            let waiting = hive.store.create_task("Builds on it", WORKSPACE).unwrap();
            waits_on(&hive, waiting.id, task);
            record_merge(&hive, task, MERGED, MERGED + 60);
        }
        let now = MERGED + 3_600;

        release_card_by(&hive, spare, carded, None);
        let refused = hive.store.merged_work_waiting_candidates(now).unwrap();
        assert_eq!(refused.len(), 1, "a refused card holds nothing");
        assert_eq!(refused[0].releaser, hive.worker);

        let card = release_card_by(&hive, spare, carded, Some(MERGED + 120));
        assert!(
            hive.store
                .merged_work_waiting_candidates(MERGED + 120 + 86_401)
                .unwrap()
                .len()
                == 1,
            "a grant a day old is past what Swarm watches"
        );
        assert!(raise_all(&hive, now).is_empty());
        assert!(swarm_messages(&hive, carded).is_empty());
        assert!(swarm_messages(&hive, sibling).is_empty());
        assert!(waiting_rows(&hive, now).is_empty());

        run_and_read_back(&hive, spare, card);
        raise_all(&hive, now);
        let reminded = [carded, sibling]
            .into_iter()
            .flat_map(|task| swarm_messages(&hive, task))
            .collect::<Vec<_>>();
        assert_eq!(reminded.len(), 1, "one reminder for the line");
        assert_eq!(
            reminded[0].recipient_worker_id,
            Some(hive.worker.to_string())
        );
        assert_eq!(waiting_rows(&hive, now).len(), 1);
    }

    #[test]
    fn a_releaser_is_named_only_when_parking_and_only_a_worker() {
        let hive = hive();
        let task = reviewed_task(&hive, "Ship the fix");
        assert!(matches!(
            hive.store.transition_task_parking(
                task,
                TaskState::Active,
                "",
                crate::Parking {
                    releaser: Some(hive.worker),
                    ships_after: None,
                },
                &TaskActivityActor::system(),
            ),
            Err(TaskStoreError::ReleaserOnlyWhenParking)
        ));
        let queen = hive.store.ensure_queen(WORKSPACE).unwrap();
        assert_eq!(queen.role, WorkerRole::Queen);
        assert!(matches!(
            hive.store.transition_task_parking(
                task,
                TaskState::AwaitingRelease,
                "",
                crate::Parking {
                    releaser: Some(queen.id),
                    ships_after: None,
                },
                &TaskActivityActor::system(),
            ),
            Err(TaskStoreError::ReleaserNotAWorker)
        ));
        assert_eq!(
            hive.store.get_task(task).unwrap().state,
            TaskState::Review,
            "a refused name parks nothing"
        );
    }

    #[test]
    fn swarm_reminds_only_a_worker() {
        let hive = hive();
        let task = hive.store.create_task("Anything", WORKSPACE).unwrap();
        for (from, to) in [
            (MessageEnd::swarm(), MessageEnd::queen()),
            (MessageEnd::queen(), MessageEnd::swarm()),
            (MessageEnd::worker(hive.worker), MessageEnd::swarm()),
        ] {
            assert!(matches!(
                hive.store
                    .send_task_message(task.id, from, to, "hello", PARKED),
                Err(TaskStoreError::InvalidTaskMessage { .. })
            ));
        }
    }
    /// ADR 0246: a workspace's longest Awaiting release stay is Queen's once
    /// it has waited a day, whatever git says of its merge, in her wake and in
    /// its next move. A pending card holds it, and the operator's answer
    /// starts its clock again (ADR 0181).
    #[test]
    fn the_longest_release_wait_past_a_day_is_queens_without_git() {
        let hive = hive();
        let now: i64 = hive
            .store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap();
        let hour = 3_600;
        let older = park(&hive, "Squashed and parked longest", now - 23 * hour);
        let newer = park(&hive, "Squashed and parked later", now - 22 * hour);
        // Its releaser works on something else, so its limit is the day
        // (ADR 0300).
        busy_with(&hive, hive.session, "Petal's own work");
        let actionable = || {
            crate::queen_conductor::actionable_count(&hive.store.connection().unwrap(), now)
                .unwrap()
        };
        let owner = |task: TaskId| hive.store.get_task(task).unwrap().next_move_owner;
        let within = actionable();
        assert_eq!(owner(older), NextMoveOwner::Release, "under a day");

        at(&hive, older, now - 30 * hour);
        at(&hive, newer, now - 25 * hour);
        assert_eq!(actionable(), within + 1, "the longest wait alone");
        assert_eq!(owner(older), NextMoveOwner::Queen);
        assert_eq!(owner(newer), NextMoveOwner::Release);

        let card = operator_card(&hive, older, "Swap it to production");
        assert_eq!(owner(older), NextMoveOwner::Release, "the card holds it");
        assert_eq!(owner(newer), NextMoveOwner::Queen, "the next one heads it");
        assert_eq!(actionable(), within + 1);

        answer(&hive, card, now - hour);
        let granted = |by: Option<String>| {
            hive.store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE decision_requests SET granted_by_queen = ?2 WHERE id = ?1",
                    params![card.to_string(), by],
                )
                .unwrap();
        };
        granted(Some(hive.worker.to_string()));
        assert_eq!(owner(older), NextMoveOwner::Queen, "her grant is no answer");
        granted(None);
        assert_eq!(
            owner(older),
            NextMoveOwner::Release,
            "its clock started again"
        );
        assert_eq!(owner(newer), NextMoveOwner::Queen);
    }

    /// Puts the worker on `session` to work on a task of its own.
    fn busy_with(hive: &Hive, session: WorkerSessionId, title: &str) -> TaskId {
        let task = hive.store.create_task(title, WORKSPACE).unwrap();
        hive.store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        hive.store.assign_task(task.id, session).unwrap();
        hive.store
            .transition_task(task.id, TaskState::Active)
            .unwrap();
        task.id
    }

    /// ADR 0300: when whoever releases it has nothing Active, a workspace's
    /// longest stay is Queen's after four hours, not a day. A releaser busy
    /// with other work keeps the day, the worker she named is the one read,
    /// and a release that waits for a task she named is still not hers.
    #[test]
    fn an_idle_releasers_wait_is_queens_after_four_hours() {
        let hive = hive();
        let now: i64 = hive
            .store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap();
        let hour = 3_600;
        let stay = park(&hive, "Merged while its worker rests", now - 4 * hour + 60);
        let actionable = || {
            crate::queen_conductor::actionable_count(&hive.store.connection().unwrap(), now)
                .unwrap()
        };
        let owner = |task: TaskId| hive.store.get_task(task).unwrap().next_move_owner;
        let within = actionable();
        assert_eq!(owner(stay), NextMoveOwner::Release, "under four hours");

        at(&hive, stay, now - 4 * hour - 60);
        assert_eq!(owner(stay), NextMoveOwner::Queen, "nothing Active");
        assert_eq!(actionable(), within + 1);

        busy_with(&hive, hive.session, "Petal's own work");
        assert_eq!(owner(stay), NextMoveOwner::Release, "its releaser is busy");
        assert_eq!(actionable(), within);
        at(&hive, stay, now - 24 * hour - 60);
        assert_eq!(owner(stay), NextMoveOwner::Queen, "busy keeps the day");

        let (_, fern) = another_worker(&hive, "Fern", "/workspace/fern");
        let (lark, lark_session) = another_worker(&hive, "Lark", "/workspace/lark");
        let named = reviewed_task_by(&hive, fern, "Lark releases this one");
        hive.store
            .transition_task_parking(
                named,
                TaskState::AwaitingRelease,
                "Lark releases it",
                crate::Parking {
                    releaser: Some(lark),
                    ships_after: None,
                },
                &TaskActivityActor::system(),
            )
            .unwrap();
        at(&hive, named, now - 5 * hour);
        busy_with(&hive, fern, "Fern's own work");
        assert_eq!(owner(named), NextMoveOwner::Queen, "Lark, not Fern");
        let larks = busy_with(&hive, lark_session, "Lark's own work");
        assert_eq!(owner(named), NextMoveOwner::Release, "Lark is busy");
        hive.store
            .transition_task(larks, TaskState::Review)
            .unwrap();
        assert_eq!(owner(named), NextMoveOwner::Queen);

        let needed = hive
            .store
            .create_task("What it ships after", WORKSPACE)
            .unwrap();
        hive.store
            .hold_release(
                named,
                &crate::ReleaseHold {
                    needed: needed.id,
                    whole_release: false,
                    reason: "its strings",
                },
                &TaskActivityActor::operator(),
                now,
            )
            .unwrap();
        assert_eq!(owner(named), NextMoveOwner::Release, "a linked wait");
    }
}
