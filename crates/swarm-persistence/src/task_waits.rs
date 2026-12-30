//! What a blocked task waits for, who must act, and bringing it back when the
//! wait clears (ADR 0119).
//!
//! A wait row is anchored to the activity entry that moved its task into
//! Blocked, as a block reassessment is (ADR 0081). Leaving Blocked writes a new
//! entry, so the wait stops being current without anything deleting it, and
//! the row stays as history.

use std::str::FromStr;

use rusqlite::{OptionalExtension, params};
use swarm_domain::{Task, TaskActivityActor, TaskId, TaskState, TaskWait, TaskWaitKind, WorkerId};

use crate::{
    ControlRoomEventKind, DeliveryStart, TaskStore, TaskStoreError, insert_control_room_event,
};

/// How many tasks one pass brings back. The rest come back on the next pass.
const MAX_RESUMED_PER_PASS: i64 = 64;

pub(crate) fn migrate_task_waits(transaction: &rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_waits (
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             block_sequence INTEGER NOT NULL,
             kind TEXT NOT NULL
                 CHECK (kind IN ('task','decision','operator_action','outside','date')),
             needs TEXT NOT NULL CHECK (length(needs) BETWEEN 1 AND 1000),
             party TEXT CHECK (party IS NULL OR length(party) <= 120),
             resume_at INTEGER,
             created_at INTEGER NOT NULL,
             actor_kind TEXT NOT NULL,
             actor_id TEXT,
             done_at INTEGER,
             PRIMARY KEY (task_id, block_sequence),
             CHECK ((kind IN ('outside','date')) = (resume_at IS NOT NULL)),
             CHECK ((kind = 'outside') = (party IS NOT NULL)),
             CHECK (kind = 'operator_action' OR done_at IS NULL)
         );
         CREATE INDEX IF NOT EXISTS task_waits_due ON task_waits(resume_at)
             WHERE resume_at IS NOT NULL;",
    )?;
    // The work already on the board (Decision 7). Each open block gets the
    // wait its record can support, against its current block entry. A date
    // wins over a park because it is the more specific promise. Anything left
    // is untyped and stays Queen's.
    transaction.execute_batch(&format!(
        "INSERT OR IGNORE INTO task_waits
             (task_id, block_sequence, kind, needs, party, resume_at, created_at, actor_kind)
         SELECT id, block_entry, kind, needs,
                CASE WHEN kind = 'outside' THEN 'an outside party' END,
                CASE WHEN kind = 'date' THEN blocked_until
                     WHEN kind = 'outside' THEN unixepoch() + 86400 END,
                unixepoch(), 'system'
         FROM (
             SELECT t.id, {block_entry} AS block_entry, t.blocked_until,
                    CASE
                      WHEN t.blocked_until > unixepoch() THEN 'date'
                      WHEN {open_prerequisite} THEN 'task'
                      WHEN {pending_decision} THEN 'decision'
                      WHEN r.kind = 'external_condition' THEN 'outside'
                      WHEN r.kind = 'operator_deferral' THEN 'operator_action'
                    END AS kind,
                    substr(coalesce(
                        (SELECT '\"' || upstream.title || '\" finishes.' FROM task_prerequisites p
                         JOIN tasks upstream ON upstream.id = p.prerequisite_id
                         WHERE p.task_id = t.id AND upstream.removed_at IS NULL
                           AND upstream.state NOT IN ('completed','abandoned')
                         ORDER BY p.created_at LIMIT 1),
                        (SELECT 'The operator answers \"' || d.title || '\".' FROM task_decision_membership m
                         JOIN decision_requests d ON d.id = m.decision_id
                         WHERE m.task_id = t.id AND d.state = 'pending'
                         ORDER BY d.created_at LIMIT 1),
                        NULLIF(json_extract(r.input_payload, '$.condition'), ''),
                        CASE WHEN t.blocked_until > unixepoch()
                             THEN 'Nothing can happen until this date.' END,
                        'Recorded from the block this task was already in.'), 1, 1000) AS needs
             FROM tasks t
             LEFT JOIN queen_task_review_receipts r
               ON r.task_id = t.id AND r.kind IN ('operator_deferral','external_condition')
             WHERE t.state = 'blocked' AND t.removed_at IS NULL
         )
         WHERE kind IS NOT NULL AND block_entry IS NOT NULL;",
        block_entry = BLOCK_ENTRY,
        open_prerequisite = "EXISTS(SELECT 1 FROM task_prerequisites p
             JOIN tasks upstream ON upstream.id = p.prerequisite_id
             WHERE p.task_id = t.id AND upstream.removed_at IS NULL
               AND upstream.state NOT IN ('completed','abandoned'))",
        pending_decision = "EXISTS(SELECT 1 FROM task_decision_membership m
             JOIN decision_requests d ON d.id = m.decision_id
             WHERE m.task_id = t.id AND d.state = 'pending')",
    ))?;
    transaction.pragma_update(None, "user_version", crate::TASK_WAITS_SCHEMA_MARKER)
}

/// Admits a wait on Queen, and brings the blocks already parked on her into
/// her queue (ADR 0166).
///
/// The table is rebuilt because its CHECKs name the kinds. Then the current
/// wait of each open block whose party is Queen alone becomes hers: no party
/// and no recheck, its words untouched. Waits on blocks the task has since
/// left are history and stay as they were written.
pub(crate) fn migrate_queen_waits(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE task_waits_v224 (
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             block_sequence INTEGER NOT NULL,
             kind TEXT NOT NULL
                 CHECK (kind IN ('task','decision','operator_action','outside','date','queen')),
             needs TEXT NOT NULL CHECK (length(needs) BETWEEN 1 AND 1000),
             party TEXT CHECK (party IS NULL OR length(party) <= 120),
             resume_at INTEGER,
             created_at INTEGER NOT NULL,
             actor_kind TEXT NOT NULL,
             actor_id TEXT,
             done_at INTEGER,
             PRIMARY KEY (task_id, block_sequence),
             CHECK ((kind IN ('outside','date')) = (resume_at IS NOT NULL)),
             CHECK ((kind = 'outside') = (party IS NOT NULL)),
             CHECK (kind IN ('operator_action','queen') OR done_at IS NULL)
         );
         -- Named, not `SELECT *`, so a column added later cannot shift one.
         INSERT INTO task_waits_v224
                 (task_id, block_sequence, kind, needs, party, resume_at,
                  created_at, actor_kind, actor_id, done_at)
             SELECT task_id, block_sequence, kind, needs, party, resume_at,
                    created_at, actor_kind, actor_id, done_at
             FROM task_waits;
         DROP TABLE task_waits;
         ALTER TABLE task_waits_v224 RENAME TO task_waits;
         CREATE INDEX task_waits_due ON task_waits(resume_at)
             WHERE resume_at IS NOT NULL;",
    )?;
    let open_block = format!(
        "kind = 'outside' AND lower(trim(party)) = 'queen'
         AND block_sequence = (SELECT {BLOCK_ENTRY} FROM tasks t
             WHERE t.id = task_waits.task_id AND t.state = 'blocked'
               AND t.removed_at IS NULL)"
    );
    // Said in each task's history, so a reader can tell why a task that was
    // due back at its Recheck is in Queen's queue instead.
    transaction.execute(
        &format!(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
             SELECT task_id, 'noted', ?1, 'system', NULL
             FROM task_waits WHERE {open_block}"
        ),
        [QUEEN_WAIT_MIGRATED],
    )?;
    transaction.execute(
        &format!(
            "UPDATE task_waits SET kind = 'queen', party = NULL, resume_at = NULL
             WHERE {open_block}"
        ),
        [],
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Moves each open outside wait whose party is the operator under another
/// name, "a tester, through the operator", to Needs you as an operator action
/// (ADR 0210). It rested in Scheduled until its Recheck, where nobody asked
/// the operator. The same rule refuses that form at block time from now on.
///
/// Data only, and only the current block of open blocked tasks: a closed
/// block is history, left as it was written.
pub(crate) fn migrate_relayed_operator_waits(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    let open: Vec<(String, i64, String)> = transaction
        .prepare(&format!(
            "SELECT task_id, block_sequence, party FROM task_waits
             WHERE kind = 'outside'
               AND block_sequence = (SELECT {BLOCK_ENTRY} FROM tasks t
                   WHERE t.id = task_waits.task_id AND t.state = 'blocked'
                     AND t.removed_at IS NULL)"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (task_id, block_sequence, party) in open {
        if !swarm_domain::party_is_the_operator(&party) {
            continue;
        }
        // Said in the task's history, so a reader can tell why a task that
        // was due back at its Recheck is in Needs you instead.
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
             VALUES (?1, 'noted', ?2, 'system', NULL)",
            params![
                task_id,
                format!(
                    "Swarm read this block's wait on \"{party}\" as the operator's to move: \
                     it is in Needs you until they press Done, and no longer comes back at \
                     its Recheck. Its words are unchanged."
                )
            ],
        )?;
        transaction.execute(
            "UPDATE task_waits SET kind = 'operator_action', party = NULL, resume_at = NULL
             WHERE task_id = ?1 AND block_sequence = ?2",
            params![task_id, block_sequence],
        )?;
    }
    transaction.pragma_update(None, "user_version", version)
}

/// What a task parked on Queen by an earlier release says when it moves.
const QUEEN_WAIT_MIGRATED: &str = "Swarm read this block as waiting on Queen, who is on the \
     board: it is in her queue until she answers on it, and no longer comes back at its \
     Recheck. Its words are unchanged.";

/// The activity entry that put task `t` into its current state.
macro_rules! wait_block_entry {
    () => {
        "(SELECT max(entry.sequence) FROM task_activity entry
          WHERE entry.task_id = t.id AND entry.kind = 'state_changed')"
    };
}
pub(crate) use wait_block_entry;

/// Whether task `t`'s current block was entered from Draft (ADR 0152). A draft
/// was never made ready to start, so when its wait clears it goes back to
/// Queen: nothing brings it back by itself and no answer asks the operator to
/// release it. Read from the activity row that entered the block, so nothing
/// new is stored. A Jira status that moves a draft straight to Blocked writes
/// the same row outside the lifecycle, and is left as it was before.
macro_rules! block_entered_from_draft {
    () => {
        concat!(
            "EXISTS(SELECT 1 FROM task_activity entered WHERE entered.sequence = ",
            crate::task_waits::wait_block_entry!(),
            " AND entered.from_state = 'draft' AND entered.actor_kind IS NOT 'jira')"
        )
    };
}
pub(crate) use block_entered_from_draft;

/// Whether task `t`'s structured gates are clear: every prerequisite done and
/// no linked decision pending.
macro_rules! wait_gates_clear {
    () => {
        "NOT EXISTS(SELECT 1 FROM task_prerequisites p
             LEFT JOIN tasks upstream ON upstream.id = p.prerequisite_id
             WHERE p.task_id = t.id AND (upstream.id IS NULL
                 OR upstream.removed_at IS NOT NULL OR upstream.state != 'completed'))
         AND NOT EXISTS(SELECT 1 FROM task_decision_membership m
             JOIN decision_requests d ON d.id = m.decision_id
             WHERE m.task_id = t.id AND d.state = 'pending')"
    };
}
pub(crate) use wait_gates_clear;

/// When wait `$wait` on task `$task` comes back: its own Recheck or date, or the
/// hold recorded on the task when that is later (ADR 0081). Null for a wait
/// with no time.
///
/// ⚠️ TWO TIMES, AND ONLY THE WAIT'S WAS READ. Queen held a task until July
/// 2027 on the operator's word, and it came back in December on the 30-day
/// Recheck its worker had written before (2026-12-26). Both are kept, so
/// clearing the hold leaves the Recheck as it was.
macro_rules! wait_returns_at {
    ($wait:literal, $task:literal) => {
        concat!(
            "MAX(",
            $wait,
            ".resume_at, IFNULL(",
            $task,
            ".blocked_until, ",
            $wait,
            ".resume_at))"
        )
    };
}
pub(crate) use wait_returns_at;

/// The current wait on task `t` as JSON, for the task projection. Only while
/// blocked, and only the row anchored to the current block entry. One
/// definition, shared by the projection and by `resume_cleared_waits`, so what
/// the board calls cleared is exactly what comes back.
macro_rules! current_wait_json {
    () => {
        concat!(
            "(SELECT json_object('kind', w.kind, 'needs', w.needs, 'party', w.party,
                 'resume_at', ",
            crate::task_waits::wait_returns_at!("w", "t"),
            ", 'done_at', w.done_at,
                 'cleared', json(CASE WHEN ",
            crate::task_waits::wait_cleared!(),
            " THEN 'true' ELSE 'false' END),
                 'entered_from_draft', json(CASE WHEN ",
            crate::task_waits::block_entered_from_draft!(),
            " THEN 'true' ELSE 'false' END))
              FROM task_waits w
              WHERE t.state = 'blocked' AND w.task_id = t.id AND w.block_sequence = ",
            crate::task_waits::wait_block_entry!(),
            ")"
        )
    };
}
pub(crate) use current_wait_json;

/// Whether wait `w` on task `t` has cleared now.
macro_rules! wait_cleared {
    () => {
        concat!(
            "((",
            crate::task_waits::wait_gates_clear!(),
            ") AND (w.kind IN ('task','decision')
                OR (w.kind IN ('operator_action','queen') AND w.done_at IS NOT NULL)
                OR (w.kind IN ('outside','date') AND ",
            crate::task_waits::wait_returns_at!("w", "t"),
            " <= unixepoch())))"
        )
    };
}
pub(crate) use wait_cleared;

/// Whether a typed wait still holds the task aliased `$task` at `$now`: an
/// operator action not yet done, or an outside or date wait before its time.
/// Waits on a task or a decision are left to the gates themselves, which every
/// caller already reads. One definition for Queen's wake count and the two
/// blocked-work alarms, which exist to catch work nobody owns, and a typed wait
/// names its owner.
macro_rules! typed_wait_holds {
    ($task:literal, $now:literal) => {
        concat!(
            "(EXISTS (SELECT 1 FROM task_waits wait WHERE wait.task_id = ",
            $task,
            ".id AND wait.block_sequence = (SELECT max(entry.sequence) FROM task_activity entry
                 WHERE entry.task_id = ",
            $task,
            ".id AND entry.kind = 'state_changed')
               AND ((wait.kind = 'operator_action' AND wait.done_at IS NULL)
                 OR (wait.kind IN ('outside','date') AND ",
            crate::task_waits::wait_returns_at!("wait", $task),
            " > ",
            $now,
            "))))"
        )
    };
}
pub(crate) use typed_wait_holds;

/// Whether the task aliased `$task` waits on Queen's answer now (ADR 0166).
///
/// Deliberately NOT part of `typed_wait_holds`: a wait on Queen names her, so
/// it wakes her, and the alarms that catch blocked work nobody acts on still
/// count it. Her silence escalates instead of resting on a timer.
macro_rules! queen_wait_holds {
    ($task:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM task_waits wait WHERE wait.task_id = ",
            $task,
            ".id AND wait.kind = 'queen' AND wait.done_at IS NULL
               AND wait.block_sequence = (SELECT max(entry.sequence) FROM task_activity entry
                 WHERE entry.task_id = ",
            $task,
            ".id AND entry.kind = 'state_changed'))"
        )
    };
}
pub(crate) use queen_wait_holds;

/// Whether work that can still finish holds the task aliased `$task`: a
/// prerequisite neither completed, abandoned nor removed. One that never will
/// finish holds nothing, so its dependent comes back to Queen to re-route
/// (ADR 0135).
///
/// ONE DEFINITION for what wakes Queen and what her run must cover (ADR 0241).
/// The attention rows that wake her once left it out: at 00:20Z on 2026-12-11,
/// 43 of the 52 rows waking her sat on Review or Blocked work behind an
/// unfinished prerequisite. She ran 795 times on 2026-12-10 and finished 508
/// runs with nothing to do, because everything she was shown was rightly not
/// hers yet.
macro_rules! unfinished_prerequisite_holds {
    ($task:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM task_prerequisites gate
                 JOIN tasks upstream ON upstream.id = gate.prerequisite_id
                 WHERE gate.task_id = ",
            $task,
            ".id AND upstream.removed_at IS NULL
                   AND upstream.state NOT IN ('completed','abandoned'))"
        )
    };
}
pub(crate) use unfinished_prerequisite_holds;

/// Whether a decision still waiting for an answer names the task aliased
/// `$task`. Its answer is the next move, so the task is not Queen's to judge
/// meanwhile. A command card that is Queen's to grant wakes her by its own rule
/// (ADR 0158).
macro_rules! pending_decision_holds {
    ($task:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM task_decision_membership membership
                 JOIN decision_requests decision ON decision.id = membership.decision_id
                 WHERE membership.task_id = ",
            $task,
            ".id AND decision.state = 'pending')"
        )
    };
}
pub(crate) use pending_decision_holds;

/// Whether Queen has since asked the worker of the returned review aliased
/// `$returned` something newer on its task that needs an answer, not
/// withdrawn, and the worker has written to her after it (ADR 0297). She moved
/// past her hand-back when she asked again, and the worker answered what she
/// asked last, so the hand-back no longer holds the task.
///
/// Until the worker writes, the hand-back holds as before: the worker owes
/// her either way, and nothing settles on the worker's silence.
///
/// ⚠️ A HAND-BACK SHE HAD MOVED PAST HELD MERGED WORK FOR HOURS. She handed a
/// review back, then sent a GO, and the worker answered the GO without naming
/// the hand-back. On 2026-12-15 five Reviews sat as the worker's move that
/// way, off her list, and three already merged were refused Awaiting release
/// on every pass. In the week before, 11 of 289 hand-backs were held so, 8 of
/// them never answered by name.
macro_rules! returned_review_replaced {
    ($returned:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM task_messages newer
                 WHERE newer.task_id = ",
            $returned,
            ".task_id AND newer.needs_answer = 1
                   AND newer.recipient_worker_id = ",
            $returned,
            ".request_worker_id AND newer.id > ",
            $returned,
            ".request_message_id
                   AND (SELECT newer_delivery.state FROM task_message_deliveries newer_delivery
                        WHERE newer_delivery.message_id = newer.id)
                       IN ('queued','dispatching','delivered','uncertain')
                   AND EXISTS (SELECT 1 FROM task_messages answer
                       WHERE answer.task_id = newer.task_id AND answer.sender = 'worker'
                         AND answer.sender_worker_id = newer.recipient_worker_id
                         AND answer.id > newer.id))"
        )
    };
}
pub(crate) use returned_review_replaced;

/// Whether the worker on the Review task aliased `$task` owes an answer to a
/// review Queen handed back. The debt is the worker's, and the stalled-work
/// alarm follows its silence, so Queen is not woken for the task meanwhile.
/// With her messages that need an answer (`review_owed_by_worker`), the same
/// reading names the next move's owner (`NextMoveOwner::derive`).
macro_rules! returned_review_owed {
    ($task:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM task_returned_reviews returned
                 WHERE returned.task_id = ",
            $task,
            ".id AND returned.answered_at IS NULL
                   AND returned.request_message_id IS NOT NULL
                   AND returned.request_worker_id = ",
            $task,
            ".assigned_worker_id AND NOT ",
            $crate::task_waits::returned_review_replaced!("returned"),
            ")"
        )
    };
}
pub(crate) use returned_review_owed;

/// The id of the message from Queen that the worker on the Review task aliased
/// `$task` still owes an answer to, or NULL: one that needs an answer (ADR
/// 0269), which every GO does (ADR 0254), sent since the task last entered
/// Review and not yet followed by any message from that worker to her on the
/// task. Until then the next move is the worker's.
///
/// The worker's next message hands it back, whatever it says: the merge done,
/// the head moved, or an answer. So do handing it in again, reassigning it,
/// and her withdrawing the message before it is delivered. Message ids are
/// ordered by time, to the millisecond.
///
/// ⚠️ EVERY REVIEW SHE APPROVED STAYED HERS. On 2026-12-11, 109 of her runs
/// finished incomplete over a Review she had approved whose merge had not
/// run, which nothing she could record covered (ADR 0154). A plain request did
/// the same: in the week to 2026-12-12 she sent 562 on Reviews that stayed
/// hers while the worker owed the answer.
///
/// The delivery is looked up by its message. Joined instead, the planner read
/// every delivered message for each Review, which made a read of the whole
/// board ten times slower on this Hive's database.
macro_rules! unanswered_queen_message {
    ($task:literal) => {
        concat!(
            "(SELECT MAX(ask.id) FROM task_messages ask
                 WHERE ask.task_id = ",
            $task,
            ".id AND ask.needs_answer = 1 AND ask.recipient_worker_id = ",
            $task,
            ".assigned_worker_id
                   AND (SELECT ask_delivery.state FROM task_message_deliveries ask_delivery
                        WHERE ask_delivery.message_id = ask.id)
                       IN ('queued','dispatching','delivered','uncertain')
                   AND ask.created_at >= COALESCE((SELECT MAX(entry.occurred_at) FROM task_activity entry
                       WHERE entry.task_id = ",
            $task,
            ".id AND entry.kind = 'state_changed' AND entry.to_state = 'review'), 0)
                   AND NOT EXISTS (SELECT 1 FROM task_messages report
                       WHERE report.task_id = ",
            $task,
            ".id AND report.sender = 'worker' AND report.sender_worker_id = ",
            $task,
            ".assigned_worker_id AND report.id > ask.id))"
        )
    };
}
pub(crate) use unanswered_queen_message;

/// Whether the next move on the Review task aliased `$task` is its worker's:
/// a review Queen handed back that it has not answered, or a message of hers
/// that needs an answer (ADR 0254, ADR 0269). Read wherever a Review is kept
/// off Queen's list.
///
/// Her messages are read only for a Review, so the projection does not search
/// them for every task it reads.
macro_rules! review_owed_by_worker {
    ($task:literal) => {
        concat!(
            "(",
            $crate::task_waits::returned_review_owed!($task),
            " OR CASE WHEN ",
            $task,
            ".state = 'review' THEN ",
            $crate::task_waits::unanswered_queen_message!($task),
            " IS NOT NULL ELSE 0 END)"
        )
    };
}
pub(crate) use review_owed_by_worker;

/// Whether the task aliased `$task` came back from a wait set while it was
/// Active and has not moved since: its latest state change is Swarm's return
/// from Blocked to Ready, and the block it came back from was entered from
/// Active (ADR 0298). Swarm starts such work when word of it reaches its
/// worker (ADR 0302).
macro_rules! returned_unmoved {
    ($task:literal) => {
        concat!(
            "COALESCE((SELECT returned.from_state = 'blocked' AND returned.to_state = 'ready'
                         AND returned.actor_kind = 'system'
                         AND (SELECT entered.from_state FROM task_activity entered
                              WHERE entered.task_id = returned.task_id
                                AND entered.kind = 'state_changed'
                                AND entered.to_state = 'blocked'
                                AND entered.sequence < returned.sequence
                              ORDER BY entered.sequence DESC LIMIT 1) IN ('active','review')
                     FROM task_activity returned
                     WHERE returned.task_id = ",
            $task,
            ".id AND returned.kind = 'state_changed'
                     ORDER BY returned.sequence DESC LIMIT 1), 0)"
        )
    };
}

/// Whether this task came back from a wait set while it was Active and has
/// not moved since, so its brief says Swarm starts it (ADR 0302).
pub(crate) fn is_returned_unmoved(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
) -> Result<bool, TaskStoreError> {
    Ok(transaction.query_row(
        concat!(
            "SELECT ",
            returned_unmoved!("t"),
            " FROM tasks t WHERE t.id = ?1"
        ),
        [task_id.to_string()],
        |row| row.get(0),
    )?)
}

/// What reached a worker about work that came back to it (ADR 0302).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveredWord {
    /// The work's brief.
    Brief,
    /// A message on the work.
    Message,
}

/// The id of the message the worker on the Review task aliased `$task` owes an
/// answer to, or NULL: the request of a review handed back, or else Queen's
/// message that needs an answer. The stalled-work alarm names what it follows
/// by it, so a new question is a new observation.
macro_rules! review_owed_message {
    ($task:literal) => {
        concat!(
            "COALESCE((SELECT returned.request_message_id FROM task_returned_reviews returned
                 WHERE returned.task_id = ",
            $task,
            ".id AND returned.answered_at IS NULL
                   AND returned.request_worker_id = ",
            $task,
            ".assigned_worker_id AND NOT ",
            $crate::task_waits::returned_review_replaced!("returned"),
            "), ",
            $crate::task_waits::unanswered_queen_message!($task),
            ")"
        )
    };
}
pub(crate) use review_owed_message;

/// Queen has answered a blocked task's worker on it, which is what a wait on
/// her waits for (ADR 0166). Records her answer on the current wait, in the
/// transaction that records her message, and says so in the history. The
/// coordination pass brings the task back.
///
/// # Errors
/// Returns database failures.
pub(crate) fn answer_queen_wait(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    now: i64,
) -> Result<bool, TaskStoreError> {
    let changed = transaction.execute(
        &format!(
            "UPDATE task_waits SET done_at = ?2
             WHERE task_id = ?1 AND kind = 'queen' AND done_at IS NULL
               AND block_sequence = (SELECT {BLOCK_ENTRY} FROM tasks t
                   WHERE t.id = ?1 AND t.state = 'blocked' AND t.removed_at IS NULL)"
        ),
        params![task_id.to_string(), now],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    // Queen is who acted, so the history names her profile, as it does for
    // every other move she makes.
    transaction.execute(
        &format!(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
             SELECT ?1, 'noted', 'Queen answered: ' || w.needs,
                    CASE WHEN queen.id IS NULL THEN 'system' ELSE 'worker' END, queen.id
             FROM task_waits w JOIN tasks t ON t.id = w.task_id
             LEFT JOIN (SELECT id FROM worker_profiles
                        WHERE role = 'queen' AND archived_at IS NULL LIMIT 1) queen ON 1
             WHERE w.task_id = ?1 AND w.block_sequence = {BLOCK_ENTRY}"
        ),
        [task_id.to_string()],
    )?;
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(true)
}

const BLOCK_ENTRY: &str = wait_block_entry!();

/// Records the wait a block names, against the entry that made the block.
///
/// A block that names no wait in its note but has a live gate (an open
/// prerequisite or a pending decision) waits on that gate, and says so. A block
/// with neither is untyped and records nothing.
pub(crate) fn record_block_wait(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    block_sequence: i64,
    wait: Option<&TaskWait>,
    actor: &TaskActivityActor,
) -> Result<(), TaskStoreError> {
    let (kind, needs, party, resume_at) = if let Some(wait) = wait {
        (
            wait.kind,
            wait.needs.clone(),
            wait.party.clone(),
            wait.resume_at,
        )
    } else if let Some(gate) = live_gate(transaction, task_id)? {
        gate
    } else {
        return Ok(());
    };
    transaction.execute(
        "INSERT INTO task_waits
             (task_id, block_sequence, kind, needs, party, resume_at, created_at, actor_kind, actor_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, unixepoch(), ?7, ?8)",
        params![
            task_id.to_string(),
            block_sequence,
            kind.as_str(),
            needs,
            party,
            resume_at,
            actor.kind.to_string(),
            actor.id.as_deref(),
        ],
    )?;
    if let (TaskWaitKind::Outside, Some(party)) = (kind, party.as_deref()) {
        crate::silent_rechecks::note_outside_block(
            transaction,
            task_id,
            block_sequence,
            party,
            &needs,
        )?;
    }
    Ok(())
}

/// Clears the silent-Recheck item on a task's current block (ADR 0221).
///
/// Done says the operator chased the party: the task keeps waiting for its
/// next Recheck. An answer brings it back now, with the answer in its note.
fn clear_silent_recheck(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    answer: Option<&str>,
    sent: &str,
    now: i64,
) -> Result<(), TaskStoreError> {
    let block: Option<i64> = transaction
        .query_row(
            &format!(
                "SELECT {BLOCK_ENTRY} FROM tasks t
                 WHERE t.id = ?1 AND t.state = 'blocked' AND t.removed_at IS NULL"
            ),
            [task_id.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let Some(block) = block else {
        return Err(TaskStoreError::NotFound);
    };
    let Some((party, needs, rechecks)) =
        crate::silent_rechecks::clear(transaction, task_id, block, answer, now)?
    else {
        return Err(TaskStoreError::NotFound);
    };
    let note = answer.map_or_else(
        || {
            format!(
                "Done: chased {party} about \"{needs}\" after {rechecks} Rechecks with no answer. \
                 It waits for its next Recheck."
            )
        },
        |answer| {
            format!(
                "Answered for {party}, who had not answered \"{needs}\" in {rechecks} Rechecks.\n\
                 Their answer: {answer}{sent}"
            )
        },
    );
    transaction.execute(
        "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
         VALUES (?1, 'noted', ?2, 'operator', NULL)",
        params![task_id.to_string(), note],
    )?;
    if answer.is_some() {
        transaction.execute(
            "UPDATE task_waits SET resume_at = MIN(IFNULL(resume_at, ?3), ?3)
             WHERE task_id = ?1 AND block_sequence = ?2",
            params![task_id.to_string(), block, now],
        )?;
        // The operator's answer is newer than any hold on the task.
        transaction.execute(
            "UPDATE tasks SET blocked_until = NULL WHERE id = ?1",
            [task_id.to_string()],
        )?;
    }
    Ok(())
}

/// Clears each operator action a card answered, in the transaction that
/// resolves it (ADR 0255): every wait not yet done that had joined the card
/// (`asked_on!`). Needs you showed the wait on the card, so the operator
/// answered once, and the task comes back to its worker with `answer` as its
/// answer. The coordination pass brings it back, as it does after Done.
pub(crate) fn clear_operator_waits_answered_by(
    transaction: &rusqlite::Transaction<'_>,
    decision: &str,
    answer: &str,
) -> Result<(), TaskStoreError> {
    let answer: String = answer
        .trim()
        .chars()
        .take(crate::MAX_OPERATOR_WAIT_ANSWER_CHARS)
        .collect();
    let waits = transaction
        .prepare(&format!(
            "SELECT w.task_id, w.block_sequence, w.needs FROM task_waits w
             JOIN tasks t ON t.id = w.task_id
             JOIN decision_requests answered ON answered.id = ?1
             WHERE w.task_id IN (SELECT task_id FROM task_decision_membership WHERE decision_id = ?1)
               AND t.state = 'blocked' AND t.removed_at IS NULL
               AND w.kind = 'operator_action' AND w.done_at IS NULL
               AND w.block_sequence = {BLOCK_ENTRY} AND {WAS_ASKED_ON}"
        ))?
        .query_map([decision], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (task, block, needs) in &waits {
        transaction.execute(
            "UPDATE task_waits SET done_at = unixepoch(), answer = ?3
             WHERE task_id = ?1 AND block_sequence = ?2 AND done_at IS NULL",
            params![task, block, answer],
        )?;
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
             VALUES (?1, 'noted', ?2, 'operator', NULL)",
            params![
                task,
                format!(
                    "Answered through a card that asked for what this was waiting on: \
                     {needs}\n{answer}"
                )
            ],
        )?;
        transaction.execute(
            "DELETE FROM queen_task_review_receipts
             WHERE task_id = ?1 AND kind = 'operator_deferral'",
            [task],
        )?;
    }
    if !waits.is_empty() {
        insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    }
    Ok(())
}

/// Records the wait a Blocked NOTE names.
///
/// ⚠️ A PENDING DECISION ON THE TASK OUTRANKS "Waiting on: operator". The
/// operator's part is answering it, and Needs you already shows the decision
/// with its answers. Recorded as an operator action it showed a second time, as
/// a to-do whose Done answered nothing, and answering the decision did not
/// bring the task back. On 2026-10-21 Platform blocked on "choose whether a
/// duplicated product starts Hidden … in decision 01a16084"; the operator
/// answered it twelve minutes later and the task sat Blocked behind a card for
/// a question already answered. A worker that also owes the operator a
/// separate action names it again when the task comes back.
pub(crate) fn record_note_wait(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    block_sequence: i64,
    wait: Option<&TaskWait>,
    actor: &TaskActivityActor,
) -> Result<(), TaskStoreError> {
    let answers_a_decision = wait.is_some_and(|wait| wait.kind == TaskWaitKind::OperatorAction)
        && transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_decision_membership m
                 JOIN decision_requests d ON d.id = m.decision_id
                 WHERE m.task_id = ?1 AND d.state = 'pending')",
            [task_id.to_string()],
            |row| row.get::<_, bool>(0),
        )?;
    let wait = if answers_a_decision { None } else { wait };
    record_block_wait(transaction, task_id, block_sequence, wait, actor)
}

/// A gate linked to a task that is ALREADY blocked, with no wait recorded for
/// that block, becomes what the block waits on. Queen linking a decision to a
/// block a worker made in prose is the case: from then on the board knows what
/// ends the wait, and the task comes back when it does.
pub(crate) fn type_untyped_block(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    actor: &TaskActivityActor,
) -> Result<(), TaskStoreError> {
    let block_entry: Option<i64> = transaction
        .query_row(
            &format!(
                "SELECT {BLOCK_ENTRY} FROM tasks t
                 WHERE t.id = ?1 AND t.state = 'blocked' AND t.removed_at IS NULL
                   AND NOT EXISTS(SELECT 1 FROM task_waits w
                       WHERE w.task_id = t.id AND w.block_sequence = {BLOCK_ENTRY})"
            ),
            [task_id.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    match block_entry {
        Some(sequence) => record_block_wait(transaction, task_id, sequence, None, actor),
        None => Ok(()),
    }
}

type GateWait = (TaskWaitKind, String, Option<String>, Option<i64>);

fn live_gate(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
) -> Result<Option<GateWait>, TaskStoreError> {
    let prerequisite: Option<String> = transaction
        .query_row(
            "SELECT upstream.title FROM task_prerequisites p
             JOIN tasks upstream ON upstream.id = p.prerequisite_id
             WHERE p.task_id = ?1 AND upstream.removed_at IS NULL
               AND upstream.state NOT IN ('completed','abandoned')
             ORDER BY p.created_at LIMIT 1",
            [task_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(title) = prerequisite {
        return Ok(Some((
            TaskWaitKind::Task,
            bounded(&format!("\"{title}\" finishes.")),
            None,
            None,
        )));
    }
    // A command card Queen may grant is hers to answer first (ADR 0158); the
    // operator can still answer it themselves.
    let decision: Option<(String, bool)> = transaction
        .query_row(
            concat!(
                "SELECT d.title, ",
                crate::queen_grants::queen_card!("d"),
                " FROM task_decision_membership m
                 JOIN decision_requests d ON d.id = m.decision_id
                 WHERE m.task_id = ?1 AND d.state = 'pending'
                 ORDER BY d.created_at LIMIT 1"
            ),
            [task_id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(decision.map(|(title, queens)| {
        let needs = if queens {
            format!("Queen answers \"{title}\", or the operator does.")
        } else {
            format!("The operator answers \"{title}\".")
        };
        (TaskWaitKind::Decision, bounded(&needs), None, None)
    }))
}

fn bounded(value: &str) -> String {
    if value.len() <= 1000 {
        return value.to_owned();
    }
    let mut end = 1000;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

/// How the decisions a block waited on were settled while it waited.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SettledDecisions {
    by_operator: i64,
    by_queen: i64,
    withdrawn: i64,
}

impl SettledDecisions {
    /// The note on the task this brings back.
    ///
    /// ⚠️ IT NAMES WHO SETTLED THEM. Queen's grant lets one command run and is
    /// not the operator's ruling, and a withdrawn card was answered by nobody.
    /// This line said the operator answered either way, for good, in the
    /// history a worker reads to learn what was decided.
    fn note(self) -> String {
        let settled = match (self.by_operator, self.by_queen, self.withdrawn) {
            // Its link was removed, so nothing here says how it ended.
            (0, 0, 0) => {
                return "Came back by itself: the decision it was waiting on no longer holds it. \
                        Read the task before going on."
                    .to_owned();
            }
            (_, 0, 0) => "the operator answered the decision it was waiting on. Read the answer",
            (0, _, 0) => {
                "Queen granted the command card it was waiting on. That is her grant, not the \
                 operator's answer. Read her note on it"
            }
            (0, 0, _) => {
                "the decision it was waiting on was withdrawn, so nobody answered it. Read why"
            }
            (operator, queen, withdrawn) => {
                let parts = [
                    (operator, "answered by the operator"),
                    (
                        queen,
                        "granted by Queen, which is not the operator's answer",
                    ),
                    (withdrawn, "withdrawn with no answer"),
                ]
                .into_iter()
                .filter(|(count, _)| *count > 0)
                .map(|(count, how)| format!("{count} {how}"))
                .collect::<Vec<_>>()
                .join("; ");
                return format!(
                    "Came back by itself: every decision it was waiting on is settled: {parts}. \
                     Read each one before going on."
                );
            }
        };
        format!("Came back by itself: {settled} before going on.")
    }
}

/// What the operator did about a wait on them, for the note that brings its
/// task back.
///
/// Done says the operator did it. An answer is only quoted, since it may say
/// that they did it or that they did not (ADR 0329), and the worker goes on
/// from it (ADR 0196). A long answer is pointed to: the
/// note is bounded, and the history line the operator's answer wrote keeps it
/// whole.
fn operator_move(needs: &str, answer: Option<&str>) -> String {
    match answer {
        None => format!("the operator pressed Done on \"{needs}\""),
        Some(answer) if answer.chars().count() <= crate::MAX_QUOTED_OPERATOR_WAIT_ANSWER_CHARS => {
            format!("the operator answered \"{needs}\": \"{answer}\"")
        }
        Some(_) => format!(
            "the operator answered \"{needs}\" at length: their answer is the history line just \
             before this one"
        ),
    }
}

/// What one pass of `resume_cleared_waits` did.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ResumedWaits {
    /// Tasks moved from Blocked to Ready.
    pub resumed: Vec<TaskId>,
    /// Tasks whose wait cleared but that could not move yet, and why.
    pub held: Vec<(TaskId, String)>,
    /// Tasks whose prerequisite was abandoned during the block, now waiting
    /// on Queen to decide whether they go ahead (ADR 0240).
    pub to_queen: Vec<TaskId>,
}

/// The block's own wait has cleared, apart from its gates: a wait on tasks or
/// a decision clears with them, Done or Queen's answer clears the others, and
/// a time clears when it comes. `?1` is now.
const OWN_WAIT_CLEARED: &str = concat!(
    "(w.kind IN ('task','decision')
     OR (w.kind IN ('operator_action','queen') AND w.done_at IS NOT NULL)
     OR (w.kind IN ('outside','date') AND ",
    wait_returns_at!("w", "t"),
    " <= ?1))"
);

/// The note the worker wrote when the task entered its current block.
const BLOCK_NOTE: &str =
    "(SELECT entry.note FROM task_activity entry WHERE entry.sequence = w.block_sequence)";

/// The worker who asked for what a wait needs: whoever blocked the task, such
/// as Queen on another worker's task. When Swarm or the operator blocked it, it
/// is the worker that holds the task, or the one that filed it.
const ASKED_BY: &str = "COALESCE(
    CASE w.actor_kind WHEN 'worker' THEN w.actor_id END,
    t.assigned_worker_id,
    (SELECT created.actor_id FROM task_activity created
     WHERE created.task_id = t.id AND created.kind = 'created'
       AND created.actor_kind = 'worker'
     ORDER BY created.sequence LIMIT 1))";

/// The longest `details` an item carries, in characters.
const MAX_WAIT_DETAILS_CHARS: usize = 2000;

/// What a block note says beyond the lines that name its wait (ADR 0255).
///
/// ⚠️ THE WORKER'S INSTRUCTIONS NEVER REACHED THE OPERATOR. Needs you showed
/// only the Needs line, while the note the worker blocked with carried a
/// median of about 500 more characters: where to go, the steps, and why. A
/// quarter of the waits settled in the 14 days to 2026-12-12 came back
/// answered instead of done, one of them "Give me a link to the instructions
/// and I will do it".
fn wait_details(note: &str) -> String {
    const WAIT_LINES: [&str; 5] = [
        "waiting on:",
        "needs:",
        "recheck:",
        "source:",
        "blocked until:",
    ];
    let kept = note
        .lines()
        .filter(|line| {
            let line = line.trim_start().to_ascii_lowercase();
            !WAIT_LINES.iter().any(|label| line.starts_with(label))
        })
        .collect::<Vec<_>>()
        .join("\n");
    kept.trim().chars().take(MAX_WAIT_DETAILS_CHARS).collect()
}

/// The card that asks the operator what task `t` waits on them for, if one
/// is pending: the oldest card on the task that reaches them (ADR 0255).
///
/// ⚠️ ONE ASK, ONE ITEM. A worker blocked "Waiting on: operator", and a minute
/// later Queen filed a card on the same task asking for the same thing. Needs
/// you showed both, the operator answered both, and the answer to the card
/// did not clear the wait. Over the 7 days to 2026-12-12 that was 18 cards on
/// 13 of 108 such tasks, every card Queen's, the wait first in 16. So while
/// such a card is pending the wait joins it: the card is the item, carrying
/// the wait, and answering it clears the wait
/// (`clear_operator_waits_answered_by`). Withdrawn, it leaves the wait its own
/// item again. A command card that is still Queen's to grant reaches nobody
/// yet, so nothing joins it. The other order, a wait named while a card is
/// pending, is `record_note_wait`'s.
macro_rules! asked_on {
    ($task:literal) => {
        concat!(
            "(SELECT card.id FROM task_decision_membership card_task
                 JOIN decision_requests card ON card.id = card_task.decision_id
                 WHERE card_task.task_id = ",
            $task,
            " AND card.state = 'pending' AND NOT ",
            crate::queen_grants::queen_card!("card"),
            " ORDER BY card.created_at, card.id LIMIT 1)"
        )
    };
}

/// `asked_on!` for the task of an `operator_waits` row.
const ASKED_ON: &str = asked_on!("t.id");

/// Whether the card `answered`, just resolved, was the one wait `w` had joined:
/// it reached the operator, and no older card on the task that reaches them is
/// still pending (`asked_on!`).
const WAS_ASKED_ON: &str = concat!(
    "NOT ",
    crate::queen_grants::queen_card!("answered"),
    " AND NOT EXISTS (SELECT 1 FROM task_decision_membership card_task
         JOIN decision_requests card ON card.id = card_task.decision_id
         WHERE card_task.task_id = w.task_id AND card.state = 'pending' AND NOT ",
    crate::queen_grants::queen_card!("card"),
    " AND (card.created_at, card.id) < (answered.created_at, answered.id))"
);

/// A wait the operator owes, as Needs you shows it.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct OperatorWait {
    pub task_id: TaskId,
    pub task_title: String,
    /// The worker that holds the task.
    pub worker_name: Option<String>,
    /// The worker that asked, who may not hold the task (`ASKED_BY`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked_by: Option<WaitAsker>,
    pub needs: String,
    /// What else the worker wrote when it blocked: where, how, and why
    /// (ADR 0255). Empty when it wrote only the wait's own lines.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub details: String,
    /// The pending card this wait has joined, which asks the operator in its
    /// place: Needs you shows the wait on that card, not as its own item
    /// (ADR 0255).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked_on: Option<String>,
    /// When the operator action was named, or when the silent wait began.
    pub waiting_since: i64,
    /// Present when this is a wait off the board that three Rechecks found
    /// unanswered, rather than an operator action (ADR 0221).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub silence: Option<SilentRecheck>,
    /// Present when this is a draft or review Queen has left untouched past
    /// her limit (ADR 0249). Nothing is owed by the operator to clear it: it
    /// goes when she touches the task, or when it moves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queen_late: Option<QueenLate>,
}

/// Which of Queen's tasks is late, and when her limit passed (ADR 0249).
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct QueenLate {
    /// `draft` or `review`.
    pub state: String,
    pub due_at: i64,
}

/// The worker a wait came from, so the operator can go to it.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct WaitAsker {
    pub worker_id: String,
    pub name: String,
}

/// Who a silent wait is on, and how many Rechecks found no answer.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct SilentRecheck {
    pub party: String,
    pub rechecks: i64,
}

impl TaskStore {
    /// Every operator action still owed, every wait off the board that three
    /// Rechecks found unanswered, and every draft or review Queen has left
    /// untouched past her limit at `now`, oldest first (ADR 0119 Decision 3,
    /// ADR 0221, ADR 0249).
    ///
    /// # Errors
    /// Returns database failures.
    pub fn operator_waits(&self, now: i64) -> Result<Vec<OperatorWait>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(&format!(
            "SELECT t.id, t.title, worker.name, w.needs, w.created_at, NULL, NULL, {BLOCK_NOTE},
                    {ASKED_ON}, asker.id, asker.name
             FROM tasks t
             JOIN task_waits w ON w.task_id = t.id AND w.block_sequence = {BLOCK_ENTRY}
             LEFT JOIN worker_profiles worker ON worker.id = t.assigned_worker_id
             LEFT JOIN worker_profiles asker ON asker.id = {ASKED_BY}
             WHERE t.state = 'blocked' AND t.removed_at IS NULL
               AND w.kind = 'operator_action' AND w.done_at IS NULL
             UNION ALL
             SELECT t.id, t.title, worker.name, w.needs, item.waiting_since, w.party, item.rechecks,
                    {BLOCK_NOTE}, NULL, asker.id, asker.name
             FROM tasks t
             JOIN task_waits w ON w.task_id = t.id AND w.block_sequence = {BLOCK_ENTRY}
             JOIN silent_rechecks item
               ON item.task_id = w.task_id AND item.block_sequence = w.block_sequence
             LEFT JOIN worker_profiles worker ON worker.id = t.assigned_worker_id
             LEFT JOIN worker_profiles asker ON asker.id = {ASKED_BY}
             WHERE t.state = 'blocked' AND t.removed_at IS NULL
               AND w.kind = 'outside' AND item.done_at IS NULL
             ORDER BY 5, 1 LIMIT 64"
        ))?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<i64>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?
                    .zip(row.get::<_, Option<String>>(10)?),
            ))
        })?;
        let mut waits = Vec::new();
        for row in rows {
            let (
                task_id,
                task_title,
                worker_name,
                needs,
                waiting_since,
                party,
                rechecks,
                note,
                asked_on,
                asked_by,
            ) = row?;
            waits.push(OperatorWait {
                task_id: TaskId::from_str(&task_id)
                    .map_err(|_| TaskStoreError::IntegrityFailure("task id".into()))?,
                task_title,
                worker_name,
                asked_by: asked_by.map(|(worker_id, name)| WaitAsker { worker_id, name }),
                needs,
                details: wait_details(note.as_deref().unwrap_or_default()),
                asked_on,
                waiting_since,
                silence: party
                    .zip(rechecks)
                    .map(|(party, rechecks)| SilentRecheck { party, rechecks }),
                queen_late: None,
            });
        }
        for late in crate::queen_limits::late_queen_work(&connection, now)? {
            waits.push(OperatorWait {
                needs: crate::queen_limits::late_work_needs(&connection, &late)?,
                task_id: late.task_id,
                task_title: late.title,
                worker_name: late.worker_name,
                asked_by: None,
                details: String::new(),
                asked_on: None,
                waiting_since: late.untouched_since,
                silence: None,
                queen_late: Some(QueenLate {
                    state: late.state,
                    due_at: late.due_at,
                }),
            });
        }
        waits.sort_by_key(|wait| (wait.waiting_since, wait.task_id.to_string()));
        Ok(waits)
    }

    /// Changes what a Blocked task waits on, in place (ADR 0239).
    ///
    /// Blocked to Blocked is not a lifecycle move, so a new date or party could
    /// only be given by sending the task through Ready, which hands it back to
    /// its worker for a moment nobody meant it to have. This replaces the wait
    /// on the current block instead, read from the same note lines a block
    /// takes: the date it comes back, or who it waits on, what they must do and
    /// when to look again. The block keeps its entry, so how long it has been
    /// blocked does not reset, and the history gets one note naming who
    /// changed it.
    ///
    /// # Errors
    /// Refuses a task that is not Blocked, a note too long for the history,
    /// and a note that names no wait or names one wrongly, with the reason.
    pub fn change_block_wait(
        &self,
        task_id: TaskId,
        note: &str,
        actor: &TaskActivityActor,
    ) -> Result<Task, TaskStoreError> {
        if note.len() > crate::MAX_TASK_ACTIVITY_NOTE_BYTES {
            return Err(TaskStoreError::InvalidTaskActivityNote);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let now: i64 = transaction.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
        let (state, block): (String, Option<i64>) = transaction
            .query_row(
                &format!(
                    "SELECT t.state, {BLOCK_ENTRY} FROM tasks t
                     WHERE t.id = ?1 AND t.removed_at IS NULL"
                ),
                [task_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(TaskStoreError::NotFound)?;
        let block = block.filter(|_| state == "blocked").ok_or_else(|| {
            TaskStoreError::InvalidTaskWait(format!(
                "Only a blocked task's wait can be changed, and this one is {state}. Move it \
                 to Blocked with the wait instead."
            ))
        })?;
        let wait = swarm_domain::parse_block_wait(note, now)
            .map_err(|error| TaskStoreError::InvalidTaskWait(error.to_string()))?
            .ok_or_else(|| {
                TaskStoreError::InvalidTaskWait(
                    "Name what it waits on: \"Blocked until: <time>\", or \"Waiting on: <who>\" \
                     with \"Needs: <what>\" and \"Recheck: <time>\". A time is 1 hour to 30 days \
                     ahead."
                        .into(),
                )
            })?;
        crate::date_sources::ensure_date_source(&transaction, task_id, note, actor)?;
        // The old wait's silent-Recheck item goes with it (ON DELETE CASCADE).
        transaction.execute(
            "DELETE FROM task_waits WHERE task_id = ?1 AND block_sequence = ?2",
            params![task_id.to_string(), block],
        )?;
        record_block_wait(&transaction, task_id, block, Some(&wait), actor)?;
        transaction.execute(
            "UPDATE tasks SET blocked_until = ?2, updated_at = unixepoch() WHERE id = ?1",
            params![
                task_id.to_string(),
                crate::block_deadline_for(TaskState::Blocked, note)
            ],
        )?;
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
             VALUES (?1, 'noted', ?2, ?3, ?4)",
            params![
                task_id.to_string(),
                format!("Changed what this waits on:\n{}", note.trim()),
                actor.kind.to_string(),
                actor.id.as_deref(),
            ],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        drop(connection);
        self.get_task(task_id)
    }

    /// The operator has done what a task was waiting on them for.
    ///
    /// Records Done on the current operator action, removes the operator-owed
    /// park receipt if one exists (ADR 0106, so the next unrelated block is not
    /// read as a park), and brings the task back if nothing else holds it.
    ///
    /// # Errors
    /// Refuses a task that owes the operator nothing, and returns database failures.
    pub fn complete_operator_wait(&self, task_id: TaskId, now: i64) -> Result<(), TaskStoreError> {
        self.clear_operator_wait(task_id, None, &[], now)
    }

    /// The operator answered what a task was waiting on them for in their own
    /// words, instead of doing it (ADR 0196).
    ///
    /// Clears the wait as Done does, and keeps the answer on it. The history
    /// says the operator answered rather than did it, and the task comes back
    /// to its worker with the answer in its note and in the brief it is handed.
    ///
    /// # Errors
    /// Refuses an empty or over-long answer and a task that owes the operator
    /// nothing, and returns database failures.
    pub fn answer_operator_wait(
        &self,
        task_id: TaskId,
        answer: &str,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        self.answer_operator_wait_with_images(task_id, answer, &[], now)
    }

    /// `answer_operator_wait`, with images the operator sent beside the words
    /// (ADR 0335). They are recorded with the answer or not at all.
    ///
    /// # Errors
    /// As `answer_operator_wait`, and refuses images the store cannot take.
    pub fn answer_operator_wait_with_images(
        &self,
        task_id: TaskId,
        answer: &str,
        images: &[crate::NewDecisionImage],
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let answer = answer.trim();
        if answer.is_empty() || answer.chars().count() > crate::MAX_OPERATOR_WAIT_ANSWER_CHARS {
            return Err(TaskStoreError::InvalidOperatorWaitAnswer);
        }
        self.clear_operator_wait(task_id, Some(answer), images, now)
    }

    /// Done and an answer in words clear a wait the same way. Only what the
    /// history says, and the answer kept on the wait, differ.
    fn clear_operator_wait(
        &self,
        task_id: TaskId,
        answer: Option<&str>,
        images: &[crate::NewDecisionImage],
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let silent = {
            let mut connection = self.connection()?;
            let transaction = connection.transaction()?;
            if !images.is_empty() {
                // The block this answers. With none there is no wait either,
                // and the clearing below refuses.
                let block: Option<i64> = transaction
                    .query_row(
                        &format!("SELECT {BLOCK_ENTRY} FROM tasks t WHERE t.id = ?1"),
                        [task_id.to_string()],
                        |row| row.get(0),
                    )
                    .optional()?
                    .flatten();
                let block = block.ok_or(TaskStoreError::NotFound)?;
                crate::wait_images::attach(&transaction, task_id, block, images, now)?;
            }
            let sent = crate::wait_images::history_words(images.len());
            let changed = transaction.execute(
                &format!(
                    "UPDATE task_waits SET done_at = ?2, answer = ?3
                     WHERE task_id = ?1 AND kind = 'operator_action' AND done_at IS NULL
                       AND block_sequence = (SELECT {BLOCK_ENTRY} FROM tasks t
                           WHERE t.id = ?1 AND t.state = 'blocked' AND t.removed_at IS NULL)"
                ),
                params![task_id.to_string(), now, answer],
            )?;
            if changed == 0 {
                // Not an operator action: a wait off the board three Rechecks
                // found unanswered, which Done and an answer clear the same
                // way (ADR 0221).
                clear_silent_recheck(&transaction, task_id, answer, &sent, now)?;
                insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
                transaction.commit()?;
                true
            } else {
                // The operator is who acted, so the history says so in its own
                // line, not only in the system's note when the task comes back.
                // An answer is not Done: they did not say they did it.
                transaction.execute(
                    &format!(
                        "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
                     SELECT ?1, 'noted',
                            CASE WHEN w.answer IS NULL THEN 'Done: ' || w.needs
                                 ELSE 'Answered in their own words instead of doing it: '
                                      || w.needs || char(10) || 'Their answer: ' || w.answer || ?2 END,
                            'operator', NULL
                     FROM task_waits w JOIN tasks t ON t.id = w.task_id
                     WHERE w.task_id = ?1 AND w.block_sequence = {BLOCK_ENTRY}"
                    ),
                    params![task_id.to_string(), sent],
                )?;
                transaction.execute(
                    "DELETE FROM queen_task_review_receipts
                 WHERE task_id = ?1 AND kind = 'operator_deferral'",
                    [task_id.to_string()],
                )?;
                insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
                transaction.commit()?;
                false
            }
        };
        // Back now if nothing else holds it. A task that cannot move yet is
        // left for the coordination pass, which reports why. Done on a silent
        // wait leaves it waiting for its Recheck.
        if !silent || answer.is_some() {
            self.resume_cleared_waits(now)?;
        }
        Ok(())
    }

    /// Brings back every blocked task whose recorded wait has cleared
    /// (ADR 0119 Decision 4).
    ///
    /// Each moves from Blocked to Ready through the ordinary transition, as the
    /// system, with a note saying what cleared. That transition re-arms the
    /// worker's briefing, which then waits behind any Active task as usual.
    /// Only a wait recorded with the CURRENT block can bring a task back, and
    /// only when its gates are clear too; an untyped block never comes back by
    /// itself. A task that has already left Blocked is not a candidate, so this
    /// is safe to run on every pass and after every event that can clear a wait.
    /// Nor is a block entered from Draft: a draft was never made ready to start,
    /// so when its wait clears it is Queen's to move (ADR 0152).
    ///
    /// ⚠️ WORK THE OPERATOR'S ANSWER PARKED OUT OF AWAITING RELEASE GOES BACK
    /// THERE, not to Ready (ADR 0106, addendum of 2026-12-01). It was finished
    /// and accepted; Ready handed it to its worker as new work and took it out of
    /// the release queue, where the tag sweep could no longer close it. The park
    /// left Awaiting Release by a direct write outside the move table, so the
    /// return is that write's exact inverse rather than a new move anyone can
    /// make: `return_parked_release`.
    ///
    /// Runs in the coordination pass: every 30 seconds, and straight after a
    /// decision is answered or Done is pressed. A wait on Queen that she has
    /// answered comes back on the next pass (ADR 0166).
    ///
    /// # Errors
    /// Returns database failures. A task that cannot move is reported in
    /// `held` and stays for the next pass rather than failing the rest.
    pub fn resume_cleared_waits(&self, now: i64) -> Result<ResumedWaits, TaskStoreError> {
        // Task id, wait kind, needs, party, whether Done is clearing a park
        // taken from Awaiting Release, and the operator's answer in words.
        type Due = (String, String, String, Option<String>, bool, Option<String>);
        let due: Vec<Due> = {
            let connection = self.connection()?;
            let mut statement = connection.prepare(&format!(
                "SELECT t.id, w.kind, w.needs, w.party,
                        w.kind = 'operator_action' AND EXISTS(
                            SELECT 1 FROM task_activity entered
                            WHERE entered.sequence = {BLOCK_ENTRY}
                              AND entered.from_state = 'awaiting_release'),
                        COALESCE(w.answer, (SELECT item.answer FROM silent_rechecks item
                            WHERE item.task_id = w.task_id
                              AND item.block_sequence = w.block_sequence))
                 FROM tasks t
                 JOIN task_waits w ON w.task_id = t.id AND w.block_sequence = {BLOCK_ENTRY}
                 WHERE t.state = 'blocked' AND t.removed_at IS NULL
                   AND ({gates})
                   AND {OWN_WAIT_CLEARED}
                   AND NOT {from_draft}
                 ORDER BY t.position, t.id LIMIT ?2",
                gates = wait_gates_clear!(),
                from_draft = block_entered_from_draft!(),
            ))?;
            statement
                .query_map(params![now, MAX_RESUMED_PER_PASS], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                })?
                .collect::<Result<_, _>>()?
        };
        let mut outcome = ResumedWaits::default();
        for (task_id, kind, needs, party, parked_from_release, answer) in due {
            let id = TaskId::from_str(&task_id)
                .map_err(|_| TaskStoreError::IntegrityFailure("task id".into()))?;
            let operator_move = operator_move(&needs, answer.as_deref());
            if parked_from_release {
                let note = format!(
                    "Came back by itself: {operator_move}. Back in Awaiting Release, where their \
                     answer found it: the work was finished and waits only to ship."
                );
                if self.return_parked_release(id, &note)? {
                    outcome.resumed.push(id);
                }
                continue;
            }
            let note = match kind.as_str() {
                "task" => self.task_wait_note(id)?,
                "decision" => self.settled_decisions(id)?.note(),
                "operator_action" if answer.is_some() => {
                    format!("Came back by itself: {operator_move}. Go on from their answer.")
                }
                "operator_action" => format!("Came back by itself: {operator_move}."),
                "queen" => format!(
                    "Came back by itself: Queen answered on this task about \"{needs}\". Read her message before going on."
                ),
                // The operator answered for a party that had not (ADR 0221).
                "outside" if answer.is_some() => crate::silent_rechecks::answered_return_note(
                    party.as_deref(),
                    &needs,
                    answer.as_deref().unwrap_or_default(),
                ),
                "outside" => format!(
                    "Came back by itself to be rechecked: is \"{needs}\" done yet? It was waiting on {}. \
                     If not, block it again with a new Recheck time.",
                    party.as_deref().unwrap_or("an outside party")
                ),
                _ => {
                    format!("Came back by itself: the date it was waiting for has arrived. {needs}")
                }
            };
            match self.transition_task_inner(
                id,
                TaskState::Ready,
                &note,
                None,
                &TaskActivityActor::system(),
            ) {
                Ok(_) => {
                    outcome.resumed.push(id);
                    self.start_returned_work(id, now)?;
                }
                Err(error) => outcome.held.push((id, error.to_string())),
            }
        }
        // Held by work that will never finish, which this pass cannot move.
        outcome.to_queen = self.refer_abandoned_blockers(now)?;
        Ok(outcome)
    }

    /// Starts work its worker blocked while Active, or a hand-back that
    /// waited (ADR 0304), now that it has come back from its wait to a worker
    /// free to take it (ADR 0298). Work blocked
    /// before anyone started it comes back Ready as before, to be handed out
    /// (ADR 0282).
    ///
    /// The brief queued as it came back reaches the worker only when its
    /// terminal rests, and the move to Active waited on that brief. A worker
    /// still in the turn that blocked the task went straight on with it, and
    /// the board showed the work Ready with nothing Active. So Swarm starts it
    /// here, while its worker has a session open and the brief is on its way,
    /// so the task is never Active with nobody told. The ordinary transition
    /// decides the rest: a worker Active on another task, or a start date to
    /// come, leaves it Ready, as before.
    ///
    /// ⚠️ WORK RESUMED WHILE THE BOARD SAID READY. In the 24 hours to
    /// 2026-12-15 03:12Z, 34 of 196 tasks that came back were worked from
    /// Ready. 12 never went Active, and the rest went Active a median of 24
    /// minutes later. Of the ones worked with a note or a message, 13 of 14
    /// had been blocked from Active.
    ///
    /// It stays Ready behind a hand-over that ranks ahead of it (ADR 0318).
    ///
    /// # Errors
    /// Returns database failures. A move the lifecycle refuses is not one.
    fn start_returned_work(&self, id: TaskId, now: i64) -> Result<(), TaskStoreError> {
        let worker: Option<String> = self
            .connection()?
            .query_row(
                "SELECT profile.name FROM tasks t
                 JOIN worker_profiles profile ON profile.id = t.assigned_worker_id
                 WHERE t.id = ?1 AND t.state = 'ready' AND t.removed_at IS NULL
                   -- Blocked from Review only by a hand-back, which is started
                   -- work too (ADR 0304).
                   AND (SELECT entered.from_state FROM task_activity entered
                        WHERE entered.task_id = t.id AND entered.kind = 'state_changed'
                          AND entered.to_state = 'blocked'
                        ORDER BY entered.sequence DESC LIMIT 1) IN ('active','review')
                   AND EXISTS (SELECT 1 FROM worker_sessions session
                       WHERE session.worker_id = t.assigned_worker_id
                         AND session.ended_at IS NULL)
                   AND EXISTS (SELECT 1 FROM task_dispatches brief
                       WHERE brief.task_id = t.id AND brief.worker_id = t.assigned_worker_id
                         AND brief.state IN ('queued','dispatching'))",
                [id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(worker) = worker else {
            return Ok(());
        };
        if self.hand_over_goes_first(id, now)? {
            return Ok(());
        }
        match self.transition_task_inner(
            id,
            TaskState::Active,
            &format!(
                "Swarm started this as it came back to {worker}, who holds no other Active task \
                 and is being briefed on it (ADR 0298)."
            ),
            None,
            &TaskActivityActor::system(),
        ) {
            Err(TaskStoreError::Sql(error)) => Err(TaskStoreError::Sql(error)),
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// Whether a hand-over Swarm gave this task's worker, which that worker has
    /// not started, ranks ahead of this task (ADR 0318). The hand-over's brief
    /// reaches the worker first and starts it (ADR 0287), and this task's brief
    /// waits behind it and starts this one after (ADR 0302).
    ///
    /// ⚠️ TWO PASSES, TWO ORDERS. The hand-over pass gave a worker shared work
    /// to start before its own, and seconds later this task came back and was
    /// started first. That sent the hand-over back to shared work (ADR 0282)
    /// with nobody free to take it: 12 of the 32 hand-overs sent back from
    /// 2026-12-13 to 12-18 went back this way, one of them work broken for
    /// people that waited six and a half minutes.
    ///
    /// The ranking is made again first, because this task has only just come
    /// back Ready and has no place in it until then.
    fn hand_over_goes_first(&self, id: TaskId, now: i64) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        crate::ready_order::refresh_and_announce(&transaction, now)?;
        let first = transaction.query_row(
            concat!(
                "SELECT EXISTS (SELECT 1 FROM tasks t
                     JOIN tasks handed ON handed.assigned_worker_id = t.assigned_worker_id
                     WHERE t.id = ?1 AND handed.id <> t.id
                       AND handed.state = 'ready' AND handed.removed_at IS NULL
                       AND ",
                crate::shared_tasks::fresh_hand_over!("handed"),
                " AND ",
                crate::ready_order::ready_place!("handed"),
                " < ",
                crate::ready_order::ready_place!("t"),
                ")"
            ),
            [id.to_string()],
            |row| row.get(0),
        )?;
        transaction.commit()?;
        Ok(first)
    }

    /// Starts work that came back from its wait while its worker was busy, now
    /// that word of it has reached that worker: its brief, or a message on it
    /// (ADR 0302).
    ///
    /// ADR 0298 starts such work as it comes back, but only for a worker with
    /// nothing else Active. A busy worker got it back Ready with its brief
    /// queued, and nothing started it later. A worker that finished the other
    /// work and was then told of this one, by its brief or by Queen's answer,
    /// went on with it while the board said Ready.
    ///
    /// ⚠️ TOLD, AND STILL READY. In the day to 2026-12-16 11:30Z, 21 returns
    /// came back Ready to a busy worker. Five were then told to that worker
    /// with nothing else Active, three by Queen's message and two by the
    /// brief. Every one was worked next: four went Active 10 to 345 seconds
    /// later, and one was worked for three minutes from Ready and blocked
    /// again without ever going Active.
    ///
    /// Only work that has not moved since it came back starts. Work its worker
    /// set aside, and work nobody had started, stay as they are. The
    /// ordinary transition decides the rest, so a worker Active on other work
    /// still gets it Ready.
    ///
    /// # Errors
    /// Returns database failures. A move the lifecycle refuses is not one: the
    /// task stays Ready, and the result says why.
    pub fn start_returned_work_on_delivery(
        &self,
        id: TaskId,
        worker: WorkerId,
        word: DeliveredWord,
    ) -> Result<DeliveryStart, TaskStoreError> {
        let name: Option<String> = self
            .connection()?
            .query_row(
                concat!(
                    "SELECT profile.name FROM tasks t
                     JOIN worker_profiles profile ON profile.id = t.assigned_worker_id
                     WHERE t.id = ?1 AND t.assigned_worker_id = ?2 AND t.state = 'ready'
                       AND t.removed_at IS NULL AND ",
                    returned_unmoved!("t")
                ),
                params![id.to_string(), worker.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(name) = name else {
            return Ok(DeliveryStart::Ineligible);
        };
        let reached = match word {
            DeliveredWord::Brief => "its brief reached",
            DeliveredWord::Message => "a message on it reached",
        };
        match self.transition_task_inner(
            id,
            TaskState::Active,
            &format!(
                "Swarm started this when {reached} {name}, who holds no other Active task. It \
                 had come back from a wait set while it was Active (ADR 0302)."
            ),
            None,
            &TaskActivityActor::system(),
        ) {
            Ok(_) => Ok(DeliveryStart::Started(id)),
            Err(TaskStoreError::Sql(error)) => Err(TaskStoreError::Sql(error)),
            Err(refused) => Ok(DeliveryStart::Refused {
                task_id: id,
                reason: refused.to_string(),
            }),
        }
    }

    /// Why a wait on tasks is over. Every prerequisite left has finished, but
    /// one removed during the block did not: it is named, since "every task it
    /// was waiting on is complete" would be false for it.
    fn task_wait_note(&self, id: TaskId) -> Result<String, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(&format!(
            "SELECT removed.id, removed.title
             FROM tasks t
             JOIN task_activity line ON line.task_id = t.id AND line.kind = 'noted'
               AND line.sequence > {BLOCK_ENTRY}
               AND line.note LIKE '{REMOVED} %'
             JOIN tasks removed
               ON removed.id = substr(line.note, length('{REMOVED} ') + 1, 36)
             WHERE t.id = ?1
               AND NOT EXISTS(SELECT 1 FROM task_prerequisites p
                   WHERE p.task_id = t.id AND p.prerequisite_id = removed.id)
             GROUP BY removed.id
             ORDER BY min(line.sequence)",
            REMOVED = crate::task_prerequisites::REMOVED_LINE,
        ))?;
        let removed = statement
            .query_map([id.to_string()], |row| {
                let id: String = row.get(0)?;
                let title: String = row.get(1)?;
                let mut short: String = title.chars().take(80).collect();
                if short.len() < title.len() {
                    short.push('…');
                }
                Ok(format!("\"{short}\" ({id})"))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if removed.is_empty() {
            return Ok("Came back by itself: every task it was waiting on is complete.".to_owned());
        }
        let kept: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_prerequisites WHERE task_id = ?1)",
            [id.to_string()],
            |row| row.get(0),
        )?;
        let lead = if kept {
            "every task it still waited on is complete"
        } else {
            "nothing is left to wait on"
        };
        Ok(format!(
            "Came back by itself: {lead}. Removed from what it waited on, not finished: {}.",
            removed.join(", ")
        ))
    }

    /// How the decisions holding a blocked task were settled since it blocked.
    fn settled_decisions(&self, id: TaskId) -> Result<SettledDecisions, TaskStoreError> {
        Ok(self.connection()?.query_row(
            concat!(
                "SELECT COUNT(*) FILTER (WHERE d.state = 'resolved' AND d.granted_by_queen IS NULL),
                        COUNT(*) FILTER (WHERE d.state = 'resolved'
                            AND d.granted_by_queen IS NOT NULL),
                        COUNT(*) FILTER (WHERE d.state = 'withdrawn')
                 FROM tasks t
                 JOIN task_decision_membership m ON m.task_id = t.id
                 JOIN decision_requests d ON d.id = m.decision_id
                 WHERE t.id = ?1
                   AND COALESCE(d.resolved_at, d.withdrawn_at) >= (
                       SELECT entered.occurred_at FROM task_activity entered
                       WHERE entered.sequence = ",
                wait_block_entry!(),
                ")"
            ),
            [id.to_string()],
            |row| {
                Ok(SettledDecisions {
                    by_operator: row.get(0)?,
                    by_queen: row.get(1)?,
                    withdrawn: row.get(2)?,
                })
            },
        )?)
    }

    /// Sends Queen every blocked task held only by prerequisites that can
    /// never finish: abandoned, or removed from the board (ADR 0240, decision
    /// 21 of the board lanes spec).
    ///
    /// What it waited for will not come, so whether it still goes ahead is her
    /// call. Before this the task sat Blocked for good: it is released only
    /// when every prerequisite completes, and an abandoned one never does.
    /// Each dead link is removed, with a history line naming it, as Queen
    /// would have to before it could move, and the wait becomes a wait on
    /// her. Her answer to its worker brings it back Ready, as any answered
    /// wait does; abandoning it is the other answer. A block entered from
    /// Draft is already hers when it clears (ADR 0152) and is left to her.
    ///
    /// # Errors
    /// Returns database failures.
    fn refer_abandoned_blockers(&self, now: i64) -> Result<Vec<TaskId>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let due: Vec<(String, i64, String)> = {
            let mut statement = transaction.prepare(&format!(
                "SELECT t.id, w.block_sequence, min(gone.title)
                 FROM tasks t
                 JOIN task_waits w ON w.task_id = t.id AND w.block_sequence = {BLOCK_ENTRY}
                 JOIN task_prerequisites p ON p.task_id = t.id
                 JOIN tasks gone ON gone.id = p.prerequisite_id
                 WHERE t.state = 'blocked' AND t.removed_at IS NULL
                   AND (gone.removed_at IS NOT NULL OR gone.state = 'abandoned')
                   AND NOT EXISTS(SELECT 1 FROM task_prerequisites open
                       JOIN tasks upstream ON upstream.id = open.prerequisite_id
                       WHERE open.task_id = t.id AND upstream.removed_at IS NULL
                         AND upstream.state NOT IN ('completed','abandoned'))
                   AND NOT EXISTS(SELECT 1 FROM task_decision_membership m
                       JOIN decision_requests d ON d.id = m.decision_id
                       WHERE m.task_id = t.id AND d.state = 'pending')
                   AND {OWN_WAIT_CLEARED}
                   AND NOT {from_draft}
                 GROUP BY t.id, w.block_sequence
                 ORDER BY t.position, t.id LIMIT ?2",
                from_draft = block_entered_from_draft!(),
            ))?;
            statement
                .query_map(params![now, MAX_RESUMED_PER_PASS], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?
                .collect::<Result<_, _>>()?
        };
        if due.is_empty() {
            return Ok(Vec::new());
        }
        let system = TaskActivityActor::system();
        let mut referred = Vec::with_capacity(due.len());
        for (task_id, block, title) in due {
            let id = TaskId::from_str(&task_id)
                .map_err(|_| TaskStoreError::IntegrityFailure("task id".into()))?;
            let gone: Vec<String> = {
                let mut statement = transaction.prepare(
                    "SELECT p.prerequisite_id FROM task_prerequisites p
                     JOIN tasks gone ON gone.id = p.prerequisite_id
                     WHERE p.task_id = ?1 AND (gone.removed_at IS NOT NULL OR gone.state = 'abandoned')",
                )?;
                statement
                    .query_map([&task_id], |row| row.get(0))?
                    .collect::<Result<_, _>>()?
            };
            for prerequisite in gone {
                transaction.execute(
                    "DELETE FROM task_prerequisites WHERE task_id = ?1 AND prerequisite_id = ?2",
                    params![task_id, prerequisite],
                )?;
                crate::task_prerequisites::audit(
                    &transaction,
                    id,
                    TaskId::from_str(&prerequisite)
                        .map_err(|_| TaskStoreError::IntegrityFailure("task id".into()))?,
                    "It can never finish. Queen decides whether this still goes ahead.",
                    "removed",
                    &system,
                    now,
                )?;
            }
            let wait = TaskWait {
                kind: TaskWaitKind::Queen,
                needs: bounded(&format!(
                    "\"{title}\" will not finish, so what this waited for will not come. \
                     Tell its worker whether it goes ahead, or abandon it."
                )),
                party: None,
                resume_at: None,
            };
            // The old wait's silent-Recheck item goes with it (ON DELETE CASCADE).
            transaction.execute(
                "DELETE FROM task_waits WHERE task_id = ?1 AND block_sequence = ?2",
                params![task_id, block],
            )?;
            record_block_wait(&transaction, id, block, Some(&wait), &system)?;
            referred.push(id);
        }
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(referred)
    }

    /// Puts work parked out of Awaiting Release back there. The exact inverse of
    /// the park's own write in `park_when_operator_owes_the_action`, and as
    /// narrow: only a task still Blocked is moved, so one somebody moved in the
    /// meantime is left where they put it, and `false` says so.
    ///
    /// Nothing else is re-armed, because nothing else was taken away. The park
    /// queued no briefing, wrote no lifecycle intent and kept the task's named
    /// releaser, so its return owes the worker no briefing (the work is not
    /// theirs to do) and the release resumes the stay it was interrupted in.
    fn return_parked_release(&self, id: TaskId, note: &str) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let moved = transaction.execute(
            "UPDATE tasks SET state = 'awaiting_release', blocked_until = NULL,
                 updated_at = unixepoch()
             WHERE id = ?1 AND state = 'blocked' AND removed_at IS NULL",
            [id.to_string()],
        )?;
        if moved == 0 {
            return Ok(false);
        }
        let system = TaskActivityActor::system();
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, from_state, to_state, note, actor_kind, actor_id)
             VALUES (?1, 'state_changed', 'blocked', 'awaiting_release', ?2, ?3, NULL)",
            params![id.to_string(), note, system.kind.to_string()],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Who a waiting task names as moving `task`: that task's own next move,
    /// as its own row reads (ADR 0248).
    fn mover(store: &TaskStore, task: TaskId) -> swarm_domain::WaitMover {
        let row = store.get_task(task).unwrap();
        swarm_domain::WaitMover {
            owner: row.next_move_owner,
            worker_id: row.assigned_worker_id,
            workspace: row.workspace,
        }
    }
    use swarm_domain::{NextMoveOwner, ProviderKind, TaskWaitKind, WorkerSessionId};

    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    /// A store with a running worker holding one Active task.
    fn active_task(title: &str) -> (TaskStore, TaskId) {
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
        let task = store.create_task(title, "/workspace").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        (store, task.id)
    }

    fn queued_briefings(store: &TaskStore, task: TaskId) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM task_dispatches WHERE task_id = ?1 AND state = 'queued'",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// Blocks `task` on an outside wait due at `recheck`.
    fn block_until_recheck(store: &TaskStore, task: TaskId, recheck: i64) {
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Waiting on: the card\nNeeds: its command run\nRecheck: {}",
                    swarm_domain::format_rfc3339_seconds(recheck)
                ),
            )
            .unwrap();
    }

    /// ADR 0298: work its worker blocked while Active starts again as it comes
    /// back, though the worker is busy and its brief still queued. A worker
    /// repeating the move is told Swarm made it.
    #[test]
    fn work_blocked_while_active_starts_as_it_comes_back_to_a_busy_worker() {
        let (store, task) = active_task("Rotate the cache key");
        let recheck = now(&store) + 2 * 3_600;
        block_until_recheck(&store, task, recheck);

        assert_eq!(store.resume_cleared_waits(recheck).unwrap().resumed, [task]);
        let back = store.get_task(task).unwrap();
        assert_eq!(back.state, TaskState::Active);
        assert_eq!(
            queued_briefings(&store, task),
            1,
            "its brief still reaches the worker when it rests"
        );
        let started: (String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT actor_kind, note FROM task_activity
                 WHERE task_id = ?1 AND kind = 'state_changed'
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(started.0, "system");
        assert!(started.1.contains("ADR 0298"), "{}", started.1);
        assert!(matches!(
            store.transition_task(task, TaskState::Active),
            Err(TaskStoreError::StartedOnReturn { .. })
        ));
    }

    /// ADR 0298: a worker Active on other work, or with no session open, gets
    /// its returned work back Ready, as before.
    #[test]
    fn returned_work_stays_ready_for_a_worker_on_other_work_or_asleep() {
        let (store, task) = active_task("Rotate the cache key");
        let worker = store.get_task(task).unwrap().assigned_worker_id.unwrap();
        let recheck = now(&store) + 2 * 3_600;
        block_until_recheck(&store, task, recheck);
        let other = store.create_task("Patch the router", "/workspace").unwrap();
        store.transition_task(other.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(other.id, worker).unwrap();
        store.transition_task(other.id, TaskState::Active).unwrap();
        assert_eq!(store.resume_cleared_waits(recheck).unwrap().resumed, [task]);
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::Ready,
            "one Active task at a time"
        );

        let (store, task) = active_task("Rotate the cache key");
        block_until_recheck(&store, task, recheck);
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = unixepoch() WHERE ended_at IS NULL",
                [],
            )
            .unwrap();
        assert_eq!(store.resume_cleared_waits(recheck).unwrap().resumed, [task]);
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::Ready,
            "nobody would be told it started"
        );
    }

    /// Work its worker blocked while Active, back Ready because that worker
    /// was Active on other work. Returns the store, the work, the other work
    /// and the worker.
    fn returned_to_a_busy_worker() -> (TaskStore, TaskId, TaskId, swarm_domain::WorkerId) {
        let (store, task) = active_task("Rotate the cache key");
        let worker = store.get_task(task).unwrap().assigned_worker_id.unwrap();
        let recheck = now(&store) + 2 * 3_600;
        block_until_recheck(&store, task, recheck);
        let other = store.create_task("Patch the router", "/workspace").unwrap();
        store.transition_task(other.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(other.id, worker).unwrap();
        store.transition_task(other.id, TaskState::Active).unwrap();
        assert_eq!(store.resume_cleared_waits(recheck).unwrap().resumed, [task]);
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Ready);
        (store, task, other.id, worker)
    }

    fn latest_move_note(store: &TaskStore, task: TaskId) -> String {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1 AND kind = 'state_changed'
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// ADR 0302: work back Ready to a busy worker starts when its brief
    /// reaches that worker, free of the other work by then. The brief says
    /// Swarm starts it, and a worker repeating the move is told Swarm made it.
    #[test]
    fn returned_work_starts_when_its_brief_reaches_its_worker_free_of_other_work() {
        let (store, task, other, worker) = returned_to_a_busy_worker();
        assert!(
            matches!(
                store
                    .start_returned_work_on_delivery(task, worker, DeliveredWord::Brief)
                    .unwrap(),
                DeliveryStart::Refused { task_id, .. } if task_id == task
            ),
            "one Active task at a time"
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Ready);

        block_until_recheck(&store, other, now(&store) + 9 * 3_600);
        let at = now(&store);
        let briefed = store
            .claim_task_dispatches(at, &std::collections::HashSet::new())
            .unwrap();
        let brief = briefed
            .iter()
            .find(|brief| brief.task_id == task)
            .expect("its brief is still on its way");
        assert!(brief.starts_on_delivery, "the brief says Swarm starts it");
        assert!(
            store
                .complete_task_dispatch(&brief.assignment_id, brief.generation, at)
                .unwrap()
        );
        assert_eq!(
            store
                .start_returned_work_on_delivery(task, worker, DeliveredWord::Brief)
                .unwrap(),
            DeliveryStart::Started(task)
        );

        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
        assert_eq!(
            latest_move_note(&store, task),
            "Swarm started this when its brief reached RCG Networks, who holds no other Active \
             task. It had come back from a wait set while it was Active (ADR 0302)."
        );
        assert_eq!(
            store
                .start_returned_work_on_delivery(task, worker, DeliveredWord::Brief)
                .unwrap(),
            DeliveryStart::Ineligible,
            "a second delivery starts nothing again"
        );
        let repeated = store.transition_task(task, TaskState::Active).unwrap_err();
        assert!(
            matches!(repeated, TaskStoreError::StartedOnReturn { .. }),
            "{repeated}"
        );
        assert!(
            repeated.to_string().contains("Nothing is wrong"),
            "{repeated}"
        );
    }

    /// ADR 0302: a message on returned work, reaching its worker free of
    /// other work, starts it. Word to another worker, work its worker set
    /// aside since, and work nobody had started stay as they are.
    #[test]
    fn a_message_starts_returned_work_but_not_work_set_aside_or_never_started() {
        let (store, task, other, worker) = returned_to_a_busy_worker();
        block_until_recheck(&store, other, now(&store) + 9 * 3_600);
        let stranger = store
            .create_worker("Platform", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        assert_eq!(
            store
                .start_returned_work_on_delivery(task, stranger.id, DeliveredWord::Message)
                .unwrap(),
            DeliveryStart::Ineligible,
            "only word to its own worker starts it"
        );

        let at = now(&store);
        store
            .send_task_message(
                task,
                crate::MessageEnd::queen(),
                crate::MessageEnd::worker(worker),
                "Granted. Go ahead.",
                at,
            )
            .unwrap();
        let claim = store.claim_task_messages(at).unwrap().remove(0);
        assert!(
            store
                .finish_task_message(&claim, crate::TaskMessageResult::Delivered, at)
                .unwrap()
        );
        assert_eq!(
            store
                .start_returned_work_on_delivery(
                    claim.message.task_id,
                    claim.message.recipient_worker_id,
                    DeliveredWord::Message,
                )
                .unwrap(),
            DeliveryStart::Started(task)
        );
        assert_eq!(
            latest_move_note(&store, task),
            "Swarm started this when a message on it reached RCG Networks, who holds no other \
             Active task. It had come back from a wait set while it was Active (ADR 0302)."
        );

        store
            .transition_task_with_note(task, TaskState::Ready, "The router goes first.")
            .unwrap();
        assert_eq!(
            store
                .start_returned_work_on_delivery(task, worker, DeliveredWord::Message)
                .unwrap(),
            DeliveryStart::Ineligible,
            "work its worker set aside stays where it put it"
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Ready);

        let unstarted = store
            .create_task("Check the rotation", "/workspace")
            .unwrap();
        store
            .transition_task(unstarted.id, TaskState::Ready)
            .unwrap();
        store.assign_task_to_worker(unstarted.id, worker).unwrap();
        let recheck = now(&store) + 3_600;
        block_until_recheck(&store, unstarted.id, recheck);
        assert_eq!(
            store.resume_cleared_waits(recheck).unwrap().resumed,
            [unstarted.id]
        );
        assert_eq!(
            store
                .start_returned_work_on_delivery(unstarted.id, worker, DeliveredWord::Brief)
                .unwrap(),
            DeliveryStart::Ineligible,
            "work nobody had started is handed out, not started (ADR 0282)"
        );
        assert_eq!(
            store.get_task(unstarted.id).unwrap().state,
            TaskState::Ready
        );
    }

    /// The Spectrum outage was re-read by Queen every fifteen minutes for a
    /// day. Named as an outside wait, it rests until its recheck time and then
    /// comes back to its worker, briefed, to be checked.
    #[test]
    fn an_outside_wait_rests_until_its_recheck_and_then_comes_back_to_its_worker() {
        let (store, task) = active_task("Spectrum outage");
        let recheck = now(&store) + 2 * 86_400;
        let blocked = store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "CityLink NAT is enabled.\nWaiting on: Spectrum\nNeeds: X4 back to Available\nRecheck: {}",
                    swarm_domain::format_rfc3339_seconds(recheck)
                ),
            )
            .unwrap();
        let wait = blocked.wait.clone().expect("the block names a wait");
        assert_eq!(wait.kind, TaskWaitKind::Outside);
        assert_eq!(wait.party.as_deref(), Some("Spectrum"));
        assert_eq!(wait.resume_at, Some(recheck));
        assert!(!wait.cleared);
        assert_eq!(blocked.next_move_owner, NextMoveOwner::Blocked);

        assert!(
            store
                .resume_cleared_waits(recheck - 1)
                .unwrap()
                .resumed
                .is_empty()
        );
        // The worker read its first briefing long ago.
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_dispatches SET state = 'delivered', delivered_at = unixepoch()
                 WHERE task_id = ?1",
                [task.to_string()],
            )
            .unwrap();
        assert_eq!(queued_briefings(&store, task), 0);

        let outcome = store.resume_cleared_waits(recheck).unwrap();
        assert_eq!(outcome.resumed, [task]);
        let back = store.get_task(task).unwrap();
        assert_eq!(
            back.state,
            TaskState::Active,
            "started for its worker, who holds nothing else (ADR 0298)"
        );
        assert!(
            back.assigned_worker_id.is_some(),
            "it goes back to the same worker"
        );
        assert_eq!(back.wait, None, "leaving Blocked ends the wait");
        assert_eq!(
            queued_briefings(&store, task),
            1,
            "and the worker is told again"
        );
        let note: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1 AND to_state = 'ready'
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            note.contains("rechecked") && note.contains("Spectrum"),
            "{note}"
        );

        // Already back, so another pass moves nothing.
        assert!(
            store
                .resume_cleared_waits(recheck + 60)
                .unwrap()
                .resumed
                .is_empty()
        );
    }

    /// The form older briefs taught for Queen: an outside wait with a Recheck.
    /// It was recorded as an outside party's, which is nobody's move, so the
    /// task sat in no queue until the timer sent it back to a worker who found
    /// nothing changed (ADR 0166). It is refused now, with the form that
    /// works, so no block can rest that way again.
    #[test]
    fn the_form_older_briefs_taught_for_queen_no_longer_leaves_a_task_to_nobody() {
        let (store, task) = active_task("Payments B1");
        let blocked = store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Draft PR #12 is ready.\nWaiting on: Queen\nNeeds: her GO on the exact head\nRecheck: {}",
                    swarm_domain::format_rfc3339_seconds(now(&store) + 2 * 86_400)
                ),
            )
            .map(|task| task.next_move_owner);
        let Err(TaskStoreError::InvalidTaskWait(said)) = blocked else {
            panic!("a wait on Queen was left to nobody: {blocked:?}");
        };
        assert!(said.contains("Waiting on: Queen"), "{said}");
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
    }

    /// Named alone, Queen is the party. The task is in her queue, and it wakes
    /// her, until she answers its worker on it. Her answer brings it back.
    #[test]
    fn a_block_on_queen_is_in_her_queue_until_she_answers_on_it() {
        let (store, task) = active_task("Payments B1");
        let queen = store.ensure_queen("/workspace").unwrap();
        let worker = store.get_task(task).unwrap().assigned_worker_id.unwrap();
        // The clock is read first: an in-memory store has one connection.
        let wakes = |store: &TaskStore| {
            let at = now(store);
            let connection = store.connection().unwrap();
            crate::queen_conductor::actionable_count(&connection, at).unwrap()
        };
        let before = wakes(&store);
        let blocked = store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Draft PR #12 is ready.\nWaiting on: Queen\nNeeds: her GO on the exact head",
            )
            .unwrap();
        let wait = blocked.wait.clone().expect("the block names a wait");
        assert_eq!(wait.kind.as_str(), "queen");
        assert_eq!(wait.needs, "her GO on the exact head");
        assert!(!wait.cleared);
        assert_eq!(blocked.next_move_owner, NextMoveOwner::Queen);
        assert_eq!(wakes(&store), before + 1, "it wakes Queen");
        assert!(
            store
                .resume_cleared_waits(i64::MAX / 2)
                .unwrap()
                .resumed
                .is_empty(),
            "no amount of time answers for her"
        );
        // Her silence escalates, as an unattended block does, which a wait
        // naming anyone else never does: four hours to the coordinator, twelve
        // to the operator.
        let a_day_later = now(&store) + 86_400;
        let unattended = store
            .unattended_block_candidates(a_day_later, 4 * 3_600)
            .unwrap();
        assert!(unattended.iter().any(|candidate| candidate.task_id == task));
        let escalated = store
            .operator_block_escalation_candidates(a_day_later, 12 * 3_600)
            .unwrap();
        assert!(escalated.iter().any(|candidate| candidate.task_id == task));

        store
            .send_queen_worker_message(
                task,
                worker,
                swarm_domain::WorkerMessagePurpose::AssignedTask,
                "GO on abc1234.",
                None,
                now(&store),
            )
            .unwrap();

        let answered = store.get_task(task).unwrap();
        assert!(answered.wait.as_ref().is_some_and(|wait| wait.cleared));
        assert_eq!(answered.next_move_owner, NextMoveOwner::Worker);
        let outcome = store.resume_cleared_waits(now(&store)).unwrap();
        assert_eq!(outcome.resumed, [task]);
        let back = store.get_task(task).unwrap();
        assert_eq!(back.state, TaskState::Active, "started as it came back");
        assert_eq!(back.assigned_worker_id, Some(worker));
        let notes: Vec<(Option<String>, String)> = {
            let connection = store.connection().unwrap();
            let mut statement = connection
                .prepare(
                    "SELECT actor_id, note FROM task_activity
                     WHERE task_id = ?1 AND note != ''
                       AND NOT (kind = 'state_changed' AND to_state = 'active')
                     ORDER BY sequence DESC LIMIT 2",
                )
                .unwrap();
            statement
                .query_map([task.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert!(notes[0].1.contains("Queen answered"), "{notes:?}");
        assert_eq!(
            notes[1].0,
            Some(queen.id.to_string()),
            "the history names Queen as who acted"
        );
        assert!(notes[1].1.contains("her GO on the exact head"), "{notes:?}");
    }

    /// ANSWERED IS NOT CLEARED. Queen answered a task that also waited on an
    /// unfinished prerequisite. The wait stayed uncleared, read by its kind
    /// it stayed hers, and a review run asked her about it every couple of
    /// minutes. Her answer now leaves it waiting on the prerequisite.
    #[test]
    fn an_answered_wait_on_queen_with_an_open_prerequisite_leaves_her_queue() {
        let (store, task) = active_task("Draft-first editor");
        store.ensure_queen("/workspace").unwrap();
        let worker = store.get_task(task).unwrap().assigned_worker_id.unwrap();
        let upstream = store.create_task("Platform P1", "/workspace").unwrap();
        store
            .transition_task(upstream.id, TaskState::Ready)
            .unwrap();
        let back = now(&store) + 86_400;
        store
            .transition_task_with_note(
                upstream.id,
                TaskState::Blocked,
                &format!(
                    "Blocked until: {}",
                    swarm_domain::format_rfc3339_seconds(back)
                ),
            )
            .unwrap();
        store
            .add_task_prerequisite(
                task,
                upstream.id,
                "Builds on its draft model",
                &TaskActivityActor::operator(),
                1,
            )
            .unwrap();
        // What a review run must account for: an uncovered task of hers fails
        // it, and that is what asked again every couple of minutes.
        let in_review_queue =
            |store: &TaskStore| match store.queen_run_review_coverage("run").unwrap() {
                swarm_domain::QueenReviewCoverage::Missing { task_ids } => task_ids.contains(&task),
                other => {
                    assert!(
                        matches!(other, swarm_domain::QueenReviewCoverage::Covered { .. }),
                        "{other:?}"
                    );
                    false
                }
            };
        let blocked = store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: Queen\nNeeds: the full id of Platform P1",
            )
            .unwrap();
        assert_eq!(blocked.next_move_owner, NextMoveOwner::Queen);
        assert!(in_review_queue(&store), "unanswered, it is hers");

        store
            .send_queen_worker_message(
                task,
                worker,
                swarm_domain::WorkerMessagePurpose::AssignedTask,
                "Platform P1 is the prerequisite now on this task.",
                None,
                now(&store),
            )
            .unwrap();

        let answered = store.get_task(task).unwrap();
        let wait = answered.wait.clone().expect("the answered wait is kept");
        assert!(wait.done_at.is_some() && !wait.cleared, "{wait:?}");
        assert_eq!(answered.next_move_owner, NextMoveOwner::Blocked);
        assert!(!in_review_queue(&store), "answered, it is not hers");
        assert_eq!(
            (answered.lane, answered.lane_through),
            (
                Some(swarm_domain::BlockedLane::Blocked),
                Some(swarm_domain::LaneThrough {
                    task_id: upstream.id,
                    title: "Platform P1".into(),
                    returns_at: Some(back),
                    moved_by: Some(mover(&store, upstream.id)),
                })
            ),
            "Blocked by the prerequisite, with its date (ADR 0240)"
        );
        assert!(
            store
                .resume_cleared_waits(now(&store))
                .unwrap()
                .resumed
                .is_empty(),
            "the prerequisite still holds it"
        );

        store
            .remove_task_prerequisite(
                task,
                upstream.id,
                "Built without it",
                &TaskActivityActor::operator(),
                now(&store),
            )
            .unwrap();
        let freed = store.get_task(task).unwrap();
        assert_eq!(freed.next_move_owner, NextMoveOwner::Worker);
        let resumed = store.resume_cleared_waits(now(&store)).unwrap().resumed;
        assert_eq!(resumed, [task]);
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
    }

    /// Needs you carries what the worker wrote beyond the wait's own lines:
    /// where to go and how (ADR 0255). Only the Needs line reached it before.
    #[test]
    fn an_operator_wait_carries_the_instructions_its_worker_wrote() {
        let (store, task) = active_task("Remote-desktop rollout");
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Five clients need new builds.\nWaiting on: operator\nNeeds: Regenerate the five \
                 clients\n  Source: task text \"rollout\"\nIn the console, open Clients, then \
                 press Regenerate on each.",
            )
            .unwrap();
        let owed = store.operator_waits(0).unwrap();
        assert_eq!(owed[0].needs, "Regenerate the five clients");
        assert_eq!(
            owed[0].details,
            "Five clients need new builds.\nIn the console, open Clients, then press Regenerate on each."
        );

        let (store, task) = active_task("Bare wait");
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: Sign in",
            )
            .unwrap();
        let owed = store.operator_waits(0).unwrap();
        assert_eq!(owed[0].details, "", "nothing beyond the wait's own lines");
        assert!(
            serde_json::to_value(&owed[0])
                .unwrap()
                .get("details")
                .is_none(),
            "and none is sent"
        );
    }

    /// The card named the worker holding the task, so it named nobody on an
    /// unassigned one, and the wrong worker when Queen had asked.
    #[test]
    fn a_wait_names_who_asked_and_not_only_who_holds_the_task() {
        let asked = |store: &TaskStore| {
            store.operator_waits(0).unwrap()[0]
                .asked_by
                .as_ref()
                .map(|asker| asker.name.clone())
        };
        let note = "Waiting on: operator\nNeeds: Sign in";
        let (store, task) = active_task("SOA Phase E");
        let filer = store
            .create_worker("Filer", ProviderKind::ClaudeCode, "/other", false, 1)
            .unwrap();

        store
            .transition_task_with_note_as(
                task,
                TaskState::Blocked,
                note,
                &TaskActivityActor::worker(filer.id),
            )
            .unwrap();
        assert_eq!(asked(&store).as_deref(), Some("Filer"), "who blocked it");
        assert_eq!(
            store.operator_waits(0).unwrap()[0].worker_name.as_deref(),
            Some("RCG Networks")
        );

        store.transition_task(task, TaskState::Ready).unwrap();
        store
            .transition_task_with_note(task, TaskState::Blocked, note)
            .unwrap();
        assert_eq!(
            asked(&store).as_deref(),
            Some("RCG Networks"),
            "no worker blocked it, so its holder"
        );

        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET assigned_worker_id = NULL WHERE id = ?1",
                [task.to_string()],
            )
            .unwrap();
        assert_eq!(asked(&store), None, "the operator filed it");
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET actor_kind = 'worker', actor_id = ?2
                 WHERE task_id = ?1 AND kind = 'created'",
                [task.to_string(), filer.id.to_string()],
            )
            .unwrap();
        assert_eq!(asked(&store).as_deref(), Some("Filer"), "who filed it");
    }

    /// Four tasks waited on the operator while Needs you was empty.
    #[test]
    fn an_operator_action_is_owed_in_needs_you_until_done() {
        let (store, task) = active_task("SOA Phase E");
        let blocked = store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: Sign in to the Entra portal and approve M2",
            )
            .unwrap();
        assert_eq!(blocked.next_move_owner, NextMoveOwner::Operator);
        let owed = store.operator_waits(0).unwrap();
        assert_eq!(owed.len(), 1);
        assert_eq!(owed[0].task_id, task);
        assert_eq!(owed[0].needs, "Sign in to the Entra portal and approve M2");
        assert_eq!(owed[0].worker_name.as_deref(), Some("RCG Networks"));
        assert!(
            store
                .resume_cleared_waits(i64::MAX / 2)
                .unwrap()
                .resumed
                .is_empty(),
            "no amount of time clears an operator action"
        );

        store.complete_operator_wait(task, now(&store)).unwrap();

        let done_by: (String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT actor_kind, note FROM task_activity
                 WHERE task_id = ?1 AND kind = 'noted' ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            done_by,
            (
                "operator".to_owned(),
                "Done: Sign in to the Entra portal and approve M2".to_owned()
            ),
            "the history names the operator as who acted"
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
        assert!(store.operator_waits(0).unwrap().is_empty());
        assert!(matches!(
            store.complete_operator_wait(task, now(&store)),
            Err(TaskStoreError::NotFound)
        ));
    }

    /// The operator was asked to sign in to the payments dashboard and wanted
    /// to say "drive a browser yourself" instead (ADR 0196). Done could not
    /// carry that.
    #[test]
    fn an_operator_action_answered_in_words_comes_back_with_the_answer() {
        let (store, task) = active_task("Payment currencies");
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: Connect the browser extension and sign in to the payments dashboard",
            )
            .unwrap();

        store
            .answer_operator_wait(task, "  Drive a browser yourself.\n", now(&store))
            .unwrap();

        let connection = store.connection().unwrap();
        let (actor, said): (String, String) = connection
            .query_row(
                "SELECT actor_kind, note FROM task_activity
                 WHERE task_id = ?1 AND kind = 'noted' ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            actor, "operator",
            "the history names the operator as who answered"
        );
        assert_eq!(
            said,
            "Answered in their own words instead of doing it: Connect the browser extension and \
             sign in to the payments dashboard\nTheir answer: Drive a browser yourself.",
            "an answer is recorded as an answer, never as Done"
        );
        let back: String = connection
            .query_row(
                "SELECT note FROM task_activity
                 WHERE task_id = ?1 AND kind = 'state_changed' AND to_state = 'ready'
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            back,
            "Came back by itself: the operator answered \"Connect the browser extension and sign \
             in to the payments dashboard\": \"Drive a browser yourself.\". Go on from their answer."
        );
        drop(connection);
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
        assert_eq!(
            queued_briefings(&store, task),
            1,
            "its worker is briefed again"
        );
        assert!(store.operator_waits(0).unwrap().is_empty());
        assert!(matches!(
            store.answer_operator_wait(task, "Again", now(&store)),
            Err(TaskStoreError::NotFound)
        ));
        assert!(matches!(
            store.complete_operator_wait(task, now(&store)),
            Err(TaskStoreError::NotFound)
        ));
    }

    /// An empty answer is not an answer, and one longer than a decision takes
    /// is refused rather than cut. Either way the wait is still owed.
    #[test]
    fn an_empty_or_over_long_answer_is_refused_and_the_wait_stays_owed() {
        let (store, task) = active_task("Sync configuration");
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: Sign in to the identity portal and approve the second step",
            )
            .unwrap();
        let too_long = "é".repeat(crate::MAX_OPERATOR_WAIT_ANSWER_CHARS + 1);
        let longest = "é".repeat(crate::MAX_OPERATOR_WAIT_ANSWER_CHARS);
        for refused in [" \n\t ", too_long.as_str()] {
            assert!(matches!(
                store.answer_operator_wait(task, refused, now(&store)),
                Err(TaskStoreError::InvalidOperatorWaitAnswer)
            ));
            assert_eq!(store.operator_waits(0).unwrap().len(), 1, "still owed");
            assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
        }
        store
            .answer_operator_wait(task, &longest, now(&store))
            .unwrap();
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::Active,
            "the longest answer still brings it back: the note points to it"
        );
        let back: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity
                 WHERE task_id = ?1 AND kind = 'state_changed' AND to_state = 'ready'
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(back.contains("at length"), "{back}");
        assert!(!back.contains(&longest));
    }

    /// The column only holds the answer to a cleared operator action, so
    /// nothing can put words on a wait the operator did not answer.
    #[test]
    fn only_a_cleared_operator_action_can_hold_an_answer() {
        let (store, task) = active_task("Spectrum outage");
        let recheck = now(&store) + 2 * 86_400;
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Waiting on: Spectrum\nNeeds: X4 back to Available\nRecheck: {}",
                    swarm_domain::format_rfc3339_seconds(recheck)
                ),
            )
            .unwrap();
        let refused = store.connection().unwrap().execute(
            "UPDATE task_waits SET answer = 'Done it' WHERE task_id = ?1",
            [task.to_string()],
        );
        assert!(refused.is_err(), "an outside wait cannot hold an answer");

        let (store, task) = active_task("Sync configuration");
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: Sign in to the identity portal and approve the second step",
            )
            .unwrap();
        let refused = store.connection().unwrap().execute(
            "UPDATE task_waits SET answer = 'Done it' WHERE task_id = ?1",
            [task.to_string()],
        );
        assert!(
            refused.is_err(),
            "an operator action still owed cannot hold an answer"
        );
    }

    /// The answer travels in the brief its worker is handed, and stops once a
    /// later wait was answered with Done: the work has moved on (ADR 0196).
    #[test]
    fn the_brief_carries_the_last_answer_until_a_later_wait_is_done() {
        let (store, task) = active_task("Payment currencies");
        let block = |needs: &str| {
            store
                .transition_task_with_note(
                    task,
                    TaskState::Blocked,
                    &format!("Waiting on: operator\nNeeds: {needs}"),
                )
                .unwrap();
        };
        let brief = |at: i64| {
            let claims = store
                .claim_task_dispatches(at, &std::collections::HashSet::new())
                .unwrap();
            assert_eq!(claims.len(), 1, "one brief for the task");
            let answer = claims[0]
                .operator_wait_answer
                .clone()
                .map(|told| told.answer);
            assert!(
                store
                    .complete_task_dispatch(&claims[0].assignment_id, claims[0].generation, at)
                    .unwrap()
            );
            assert_eq!(
                store.get_task(task).unwrap().state,
                TaskState::Active,
                "Swarm started it as it came back"
            );
            answer
        };
        let start = now(&store);

        block("Sign in to the payments dashboard");
        store
            .answer_operator_wait(task, "Drive a browser yourself.", start)
            .unwrap();
        assert_eq!(
            brief(start + 1).as_deref(),
            Some("Drive a browser yourself.")
        );

        block("Approve the payments webhook");
        store.complete_operator_wait(task, start + 2).unwrap();
        assert_eq!(
            brief(start + 3),
            None,
            "Done on a later wait leaves nothing to quote"
        );
    }

    /// Finished work waiting on Queen's GO for a pull request is refused as a
    /// block and goes to Review (ADR 0224), and nothing is written.
    #[test]
    fn a_block_on_queen_s_go_for_a_pull_request_is_refused_toward_review() {
        let (store, task) = active_task("Payments B2");
        let refused = store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: Queen\nNeeds: her GO on PR #12 at exact head 5efae364",
            )
            .unwrap_err();
        let TaskStoreError::InvalidTaskWait(said) = refused else {
            panic!("refused as a wait: {refused:?}");
        };
        assert!(said.contains("goes to Review"), "{said}");
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: Queen\nNeeds: her GO on PR #12 at exact head 5efae364\n\
                 Still to do: the export page, which needs this merged first",
            )
            .unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
    }

    /// A wait on Queen is hers whatever else holds the task, as its next move
    /// says, so an unfinished prerequisite does not stop it waking her
    /// (ADR 0166).
    #[test]
    fn a_wait_on_queen_behind_an_unfinished_prerequisite_still_wakes_her() {
        let (store, task) = active_task("Payments B2");
        let upstream = store.create_task("Payments B1", "/workspace").unwrap();
        store
            .transition_task(upstream.id, TaskState::Ready)
            .unwrap();
        store
            .add_task_prerequisite(
                task,
                upstream.id,
                "B2 follows B1",
                &TaskActivityActor::operator(),
                1,
            )
            .unwrap();
        let wakes = |store: &TaskStore| {
            let at = now(store);
            let connection = store.connection().unwrap();
            crate::queen_conductor::actionable_count(&connection, at).unwrap()
        };
        let before = wakes(&store);
        let blocked = store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: Queen\nNeeds: whether B2 may start before B1 merges",
            )
            .unwrap();
        assert_eq!(blocked.next_move_owner, NextMoveOwner::Queen);
        assert_eq!(wakes(&store), before, "it still wakes her");
    }

    /// Blocks `task` on App Review with `needs`, as a worker does after each
    /// Recheck finds no answer, then brings it back at that Recheck and has
    /// its worker pick it up again.
    fn block_on_app_review(store: &TaskStore, task: TaskId, needs: &str) {
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Waiting on: App Review\nNeeds: {needs}\nRecheck: {}",
                    recheck(store)
                ),
            )
            .unwrap();
    }

    fn recheck_finds_nothing(store: &TaskStore, task: TaskId) {
        let back = store.resume_cleared_waits(i64::MAX / 2).unwrap();
        assert_eq!(back.resumed, vec![task], "{:?}", back.held);
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::Active,
            "Swarm started it as it came back"
        );
    }

    fn silences(store: &TaskStore) -> Vec<(TaskId, String, i64)> {
        store
            .operator_waits(0)
            .unwrap()
            .into_iter()
            .filter_map(|wait| {
                wait.silence
                    .map(|silence| (wait.task_id, silence.party, silence.rechecks))
            })
            .collect()
    }

    /// The third Recheck that finds no answer comes to the operator, and stays
    /// until they press Done or answer, or the task leaves the wait (ADR 0221).
    #[test]
    fn three_unanswered_rechecks_come_to_the_operator() {
        let (store, task) = active_task("Ship the store build");
        block_on_app_review(&store, task, "the build approved");
        for _ in 0..2 {
            recheck_finds_nothing(&store, task);
            // Spacing, case and a full stop do not make it a different need.
            block_on_app_review(&store, task, "The build  approved.");
        }
        assert!(
            silences(&store).is_empty(),
            "two unanswered Rechecks are not yet news"
        );
        recheck_finds_nothing(&store, task);
        block_on_app_review(&store, task, "the build approved");
        assert_eq!(silences(&store), vec![(task, "App Review".to_owned(), 3)]);
        let item = store
            .operator_waits(0)
            .unwrap()
            .into_iter()
            .find(|wait| wait.silence.is_some())
            .unwrap();
        assert_eq!(item.needs, "the build approved");
        let first_block: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT MIN(created_at) FROM task_waits WHERE task_id = ?1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(item.waiting_since, first_block, "how long it has waited");

        // Blocking on the same wait again carries the item.
        recheck_finds_nothing(&store, task);
        assert!(
            silences(&store).is_empty(),
            "back with its worker, it waits on nobody"
        );
        block_on_app_review(&store, task, "the build approved");
        assert_eq!(silences(&store), vec![(task, "App Review".to_owned(), 4)]);

        // Done: they chased it. The task keeps waiting for its Recheck.
        store.complete_operator_wait(task, now(&store)).unwrap();
        assert!(silences(&store).is_empty());
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
        // The count starts again after Done.
        for _ in 0..2 {
            recheck_finds_nothing(&store, task);
            block_on_app_review(&store, task, "the build approved");
        }
        assert!(silences(&store).is_empty(), "two since Done");
        recheck_finds_nothing(&store, task);
        block_on_app_review(&store, task, "the build approved");
        assert_eq!(silences(&store), vec![(task, "App Review".to_owned(), 3)]);

        // An answer brings the task back now, with the answer in its note.
        store
            .answer_operator_wait(task, "They approved it by email this morning.", now(&store))
            .unwrap();
        assert!(silences(&store).is_empty());
        let back = store.get_task(task).unwrap();
        assert_eq!(back.state, TaskState::Active);
        let said: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1 AND kind = 'state_changed'
                   AND to_state = 'ready'
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            said.contains("App Review had not answered")
                && said.contains("They approved it by email this morning."),
            "{said}"
        );
    }

    /// Another need, or another party, starts the count again; nothing is
    /// owed on a task with no item (ADR 0221).
    #[test]
    fn a_different_wait_starts_the_count_again() {
        let (store, task) = active_task("Ship the store build");
        block_on_app_review(&store, task, "the build approved");
        for needs in [
            "the build approved",
            "the screenshots approved",
            "the screenshots approved",
        ] {
            recheck_finds_nothing(&store, task);
            block_on_app_review(&store, task, needs);
        }
        assert!(
            silences(&store).is_empty(),
            "two unanswered on the new need"
        );
        recheck_finds_nothing(&store, task);
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Waiting on: Google Play\nNeeds: the screenshots approved\nRecheck: {}",
                    recheck(&store)
                ),
            )
            .unwrap();
        assert!(silences(&store).is_empty(), "another party is another wait");
        assert!(
            matches!(
                store.complete_operator_wait(task, now(&store)),
                Err(TaskStoreError::NotFound)
            ),
            "nothing is owed"
        );
    }

    /// A refused answer changes nothing, and the item goes when the task
    /// leaves the wait (ADR 0221).
    #[test]
    fn a_silent_item_survives_a_refused_answer_and_goes_with_its_wait() {
        let (store, task) = active_task("Ship the store build");
        block_on_app_review(&store, task, "the build approved");
        for _ in 0..3 {
            recheck_finds_nothing(&store, task);
            block_on_app_review(&store, task, "the build approved");
        }
        assert_eq!(silences(&store).len(), 1);
        assert!(matches!(
            store.answer_operator_wait(task, "   ", now(&store)),
            Err(TaskStoreError::InvalidOperatorWaitAnswer)
        ));
        assert_eq!(silences(&store).len(), 1, "a refused answer clears nothing");
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);

        // The worker finds an answer at the Recheck and blocks on the next step.
        recheck_finds_nothing(&store, task);
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Waiting on: App Review\nNeeds: the release date confirmed\nRecheck: {}",
                    recheck(&store)
                ),
            )
            .unwrap();
        assert!(silences(&store).is_empty(), "a new need is a new wait");
        assert!(matches!(
            store.complete_operator_wait(task, now(&store)),
            Err(TaskStoreError::NotFound)
        ));
    }

    /// A wait on another task is Blocked by it, wherever that task waits,
    /// on every listing and on a single read (ADR 0240). The row names it,
    /// with its own date while it has one.
    #[test]
    fn a_wait_on_a_dated_task_lists_as_blocked_by_it() {
        let (store, task) = active_task("Read the metrics");
        let worker = store.get_task(task).unwrap().assigned_worker_id.unwrap();
        let upstream = store.create_task("Pacing", "/workspace").unwrap();
        store
            .transition_task(upstream.id, TaskState::Ready)
            .unwrap();
        let back = now(&store) + 86_400;
        store
            .transition_task_with_note(
                upstream.id,
                TaskState::Blocked,
                &format!(
                    "Blocked until: {}",
                    swarm_domain::format_rfc3339_seconds(back)
                ),
            )
            .unwrap();
        store
            .add_task_prerequisite(
                task,
                upstream.id,
                "Reads what pacing changed",
                &TaskActivityActor::operator(),
                1,
            )
            .unwrap();
        store
            .transition_task_with_note(task, TaskState::Blocked, "Waiting for pacing.")
            .unwrap();
        let named = swarm_domain::LaneThrough {
            task_id: upstream.id,
            title: "Pacing".into(),
            returns_at: Some(back),
            moved_by: Some(mover(&store, upstream.id)),
        };
        let through = Some(named.clone());

        let read = store.get_task(task).unwrap();
        assert_eq!(read.lane, Some(swarm_domain::BlockedLane::Blocked));
        assert_eq!(read.lane_through, through);
        let listed = store
            .list_board_tasks()
            .unwrap()
            .into_iter()
            .find(|listed| listed.id == task)
            .unwrap();
        assert_eq!(
            (listed.lane, listed.lane_through.clone()),
            (Some(swarm_domain::BlockedLane::Blocked), through.clone())
        );
        // A worker's own listing reads the prerequisite it does not hold.
        let own = store.list_unfinished_tasks_assigned_to(worker).unwrap();
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].lane_through, through);

        // Once the upstream task needs someone to move it, it has no date
        // to name, and this is still Blocked by it.
        store
            .transition_task(upstream.id, TaskState::Ready)
            .unwrap();
        let read = store.get_task(task).unwrap();
        assert_eq!(
            (read.lane, read.lane_through),
            (
                Some(swarm_domain::BlockedLane::Blocked),
                Some(swarm_domain::LaneThrough {
                    returns_at: None,
                    moved_by: Some(mover(&store, upstream.id)),
                    ..named
                })
            )
        );
    }

    #[test]
    fn a_block_on_another_task_comes_back_when_that_task_completes() {
        let (store, task) = active_task("SOA Phase F");
        let upstream = store.create_task("SOA Phase E", "/workspace").unwrap();
        store
            .transition_task(upstream.id, TaskState::Ready)
            .unwrap();
        store
            .add_task_prerequisite(
                task,
                upstream.id,
                "F follows E",
                &TaskActivityActor::operator(),
                1,
            )
            .unwrap();
        let blocked = store
            .transition_task_with_note(task, TaskState::Blocked, "Waiting for Phase E.")
            .unwrap();
        assert_eq!(blocked.wait.map(|wait| wait.kind), Some(TaskWaitKind::Task));
        // Not even attempted: a wait whose gate is open is not due, rather
        // than due and refused on every pass.
        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap(),
            ResumedWaits::default()
        );

        store
            .transition_task(upstream.id, TaskState::Active)
            .unwrap();
        store
            .transition_task(upstream.id, TaskState::Review)
            .unwrap();
        store
            .transition_task(upstream.id, TaskState::Completed)
            .unwrap();

        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap().resumed,
            [task]
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
        assert_eq!(
            come_back_note(&store, task),
            "Came back by itself: every task it was waiting on is complete."
        );
    }

    /// The note a task came back with: its last move out of Blocked.
    fn come_back_note(store: &TaskStore, task: TaskId) -> String {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1
                   AND kind = 'state_changed' AND from_state = 'blocked'
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// A wait whose prerequisite was removed, not finished, comes back saying
    /// so. On 2026-12-15 a worker removed its task's only prerequisite to name
    /// a narrower wait, and the task came back reading "every task it was
    /// waiting on is complete" while that task was still Blocked.
    ///
    /// ABLATION: write the old note for every wait on tasks and the first
    /// case fails; drop the "not put back" condition and the second does.
    #[test]
    fn a_wait_whose_prerequisite_was_removed_says_it_was_removed() {
        let (store, task) = active_task("Open the cache PR");
        let finished = store.create_task("Merge the fix", "/workspace").unwrap();
        let upgrade = store
            .create_task("Upgrade production PostgreSQL", "/workspace")
            .unwrap();
        for upstream in [finished.id, upgrade.id] {
            store.transition_task(upstream, TaskState::Ready).unwrap();
            store
                .add_task_prerequisite(
                    task,
                    upstream,
                    "after both",
                    &TaskActivityActor::operator(),
                    1,
                )
                .unwrap();
        }
        store
            .transition_task_with_note(task, TaskState::Blocked, "Waiting for both.")
            .unwrap();
        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            store.transition_task(finished.id, state).unwrap();
        }
        store
            .remove_task_prerequisite(
                task,
                upgrade.id,
                "Broader than the real wait.",
                &TaskActivityActor::operator(),
                2,
            )
            .unwrap();
        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap().resumed,
            [task]
        );
        assert_eq!(
            come_back_note(&store, task),
            format!(
                "Came back by itself: every task it still waited on is complete. Removed from \
                 what it waited on, not finished: \"Upgrade production PostgreSQL\" ({}).",
                upgrade.id
            )
        );

        // Removed and put back before the block ended, it is waited on again.
        let (store, task) = active_task("Open the cache PR");
        let upgrade = store
            .create_task("Upgrade production PostgreSQL", "/workspace")
            .unwrap();
        store.transition_task(upgrade.id, TaskState::Ready).unwrap();
        let operator = TaskActivityActor::operator();
        store
            .add_task_prerequisite(task, upgrade.id, "after it", &operator, 1)
            .unwrap();
        store
            .transition_task_with_note(task, TaskState::Blocked, "Waiting for it.")
            .unwrap();
        store
            .remove_task_prerequisite(task, upgrade.id, "Too broad.", &operator, 2)
            .unwrap();
        store
            .add_task_prerequisite(task, upgrade.id, "Needed after all.", &operator, 3)
            .unwrap();
        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            store.transition_task(upgrade.id, state).unwrap();
        }
        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap().resumed,
            [task]
        );
        assert_eq!(
            come_back_note(&store, task),
            "Came back by itself: every task it was waiting on is complete."
        );

        // The case seen live: its only prerequisite removed, nothing left.
        let (store, task) = active_task("Open the cache PR");
        let upgrade = store
            .create_task("Upgrade production PostgreSQL", "/workspace")
            .unwrap();
        store.transition_task(upgrade.id, TaskState::Ready).unwrap();
        store
            .add_task_prerequisite(task, upgrade.id, "after it", &operator, 1)
            .unwrap();
        store
            .transition_task_with_note(task, TaskState::Blocked, "Waiting for it.")
            .unwrap();
        store
            .remove_task_prerequisite(task, upgrade.id, "Too broad.", &operator, 2)
            .unwrap();
        store.resume_cleared_waits(now(&store)).unwrap();
        assert_eq!(
            come_back_note(&store, task),
            format!(
                "Came back by itself: nothing is left to wait on. Removed from what it waited \
                 on, not finished: \"Upgrade production PostgreSQL\" ({}).",
                upgrade.id
            )
        );
    }

    /// A task held only by a prerequisite that was abandoned goes to Queen,
    /// not to Ready: what it waited for will not come (ADR 0240). Before this
    /// it sat Blocked for good, since Ready needs every prerequisite done.
    #[test]
    fn a_block_whose_prerequisite_is_abandoned_goes_to_queen() {
        let (store, task) = active_task("Ship the export");
        let worker = store.get_task(task).unwrap().assigned_worker_id.unwrap();
        let dropped = store
            .create_task("Old export format", "/workspace")
            .unwrap();
        let other = store.create_task("New schema", "/workspace").unwrap();
        for upstream in [dropped.id, other.id] {
            store.transition_task(upstream, TaskState::Ready).unwrap();
            store
                .add_task_prerequisite(
                    task,
                    upstream,
                    "needs both",
                    &TaskActivityActor::operator(),
                    1,
                )
                .unwrap();
        }
        store
            .transition_task_with_note(task, TaskState::Blocked, "Waiting for both.")
            .unwrap();
        store
            .transition_task_with_note(dropped.id, TaskState::Abandoned, "Not needed.")
            .unwrap();
        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap(),
            ResumedWaits::default(),
            "the other can still finish, so it is still Blocked by that"
        );
        let held = store.get_task(task).unwrap();
        assert_eq!(held.lane, Some(swarm_domain::BlockedLane::Blocked));
        assert_eq!(held.lane_through.unwrap().task_id, other.id);

        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            store.transition_task(other.id, state).unwrap();
        }
        let pass = store.resume_cleared_waits(now(&store)).unwrap();
        assert_eq!((pass.to_queen, pass.resumed), (vec![task], vec![]));
        let referred = store.get_task(task).unwrap();
        assert_eq!(referred.state, TaskState::Blocked);
        let wait = referred.wait.clone().unwrap();
        assert_eq!(wait.kind, TaskWaitKind::Queen);
        assert!(
            wait.needs.contains("\"Old export format\" will not finish"),
            "{}",
            wait.needs
        );
        assert_eq!(
            referred.lane,
            Some(swarm_domain::BlockedLane::WaitingOnOthers)
        );
        assert_eq!(referred.next_move_owner, NextMoveOwner::Queen);
        assert!(
            referred
                .prerequisites
                .iter()
                .all(|prerequisite| prerequisite.prerequisite_id != dropped.id),
            "the dead link goes, so her answer can bring it back"
        );
        let removed: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM task_activity WHERE task_id = ?1
                   AND note LIKE 'Prerequisite removed: ' || ?2 || '%'",
                params![task.to_string(), dropped.id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(removed, 1, "and the history says so");
        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap(),
            ResumedWaits::default(),
            "once: it now waits on her"
        );

        store
            .send_queen_worker_message(
                task,
                worker,
                swarm_domain::WorkerMessagePurpose::AssignedTask,
                "Go ahead without the old format.",
                None,
                now(&store),
            )
            .unwrap();
        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap().resumed,
            [task]
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
    }

    /// A gate outlives the block it was for. A prerequisite finished last
    /// month must not bring back a task blocked today for a reason nobody
    /// recorded, so only a wait recorded with the CURRENT block counts.
    #[test]
    fn a_finished_gate_does_not_bring_back_a_block_it_was_not_recorded_for() {
        let (store, task) = active_task("Revert the gateway");
        let finished = store.create_task("Earlier work", "/workspace").unwrap();
        store
            .add_task_prerequisite(
                task,
                finished.id,
                "earlier",
                &TaskActivityActor::operator(),
                1,
            )
            .unwrap();
        for state in [
            TaskState::Ready,
            TaskState::Active,
            TaskState::Review,
            TaskState::Completed,
        ] {
            store.transition_task(finished.id, state).unwrap();
        }
        let blocked = store
            .transition_task_with_note(task, TaskState::Blocked, "Waiting for the hosts file.")
            .unwrap();

        assert_eq!(blocked.wait, None, "a prose block is untyped");
        assert_eq!(blocked.next_move_owner, NextMoveOwner::Queen);
        assert!(
            store
                .resume_cleared_waits(now(&store))
                .unwrap()
                .resumed
                .is_empty()
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
    }

    #[test]
    fn a_wait_named_wrongly_refuses_the_block_and_writes_nothing() {
        let (store, task) = active_task("Spectrum outage");
        let refused = store
            .transition_task_with_note(task, TaskState::Blocked, "Waiting on: Spectrum")
            .unwrap_err();
        assert!(matches!(refused, TaskStoreError::InvalidTaskWait(_)));
        assert!(refused.to_string().contains("Needs:"), "{refused}");
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
    }

    #[test]
    fn a_new_block_does_not_inherit_the_last_ones_wait() {
        let (store, task) = active_task("SOA Phase E");
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: approve M2",
            )
            .unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        let again = store
            .transition_task_with_note(task, TaskState::Blocked, "Something else entirely.")
            .unwrap();
        assert_eq!(again.wait, None);
        assert!(store.operator_waits(0).unwrap().is_empty());
    }

    /// Assigning Active work used to skip the one-Active rule that starting
    /// it obeys, so a worker could end up holding two (ADR 0119 Decision 5).
    #[test]
    fn active_work_cannot_be_assigned_to_a_worker_already_active_elsewhere() {
        let (store, held) = active_task("Already active here");
        let busy = store.get_task(held).unwrap().assigned_worker_id.unwrap();
        let other = store
            .create_worker("Fern", ProviderKind::ClaudeCode, "/workspace", false, 2)
            .unwrap();
        store
            .bind_worker_session(other.id, WorkerSessionId::new())
            .unwrap();
        let moving = store.create_task("Active elsewhere", "/workspace").unwrap();
        store.transition_task(moving.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(moving.id, other.id).unwrap();
        store.transition_task(moving.id, TaskState::Active).unwrap();

        let refused = store.assign_task_to_worker(moving.id, busy);

        assert!(
            matches!(
                refused,
                Err(TaskStoreError::WorkerAlreadyHasActiveTask { .. })
            ),
            "{refused:?}"
        );
        assert_eq!(
            store.get_task(moving.id).unwrap().assigned_worker_id,
            Some(other.id)
        );
    }

    /// Decision 7: the open board is typed from what its record can support.
    #[test]
    fn the_migration_types_the_blocks_already_on_the_board() {
        let (store, dated) = active_task("Verify the renewals");
        store.transition_task(dated, TaskState::Blocked).unwrap();
        let held_until = now(&store) + 10 * 86_400;
        let prose = store.create_task("Untyped", "/workspace").unwrap();
        store.transition_task(prose.id, TaskState::Ready).unwrap();
        store.transition_task(prose.id, TaskState::Blocked).unwrap();
        {
            let connection = store.connection().unwrap();
            connection
                .execute(
                    "UPDATE tasks SET blocked_until = ?2 WHERE id = ?1",
                    params![dated.to_string(), held_until],
                )
                .unwrap();
            connection.execute("DELETE FROM task_waits", []).unwrap();
        }

        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        migrate_task_waits(&transaction).unwrap();
        transaction.commit().unwrap();
        drop(connection);

        let wait = store
            .get_task(dated)
            .unwrap()
            .wait
            .expect("the dated hold is typed");
        assert_eq!(wait.kind, TaskWaitKind::Date);
        assert_eq!(wait.resume_at, Some(held_until));
        assert_eq!(
            store.get_task(prose.id).unwrap().wait,
            None,
            "prose stays untyped"
        );
    }

    /// The tasks already parked on Queen by an earlier release: each open
    /// block's current wait becomes hers with its words unchanged, and it is in
    /// her queue. An outside party keeps its wait, and a block the task has
    /// since left stays as history (ADR 0166).
    #[test]
    fn the_migration_brings_the_blocks_parked_on_queen_into_her_queue() {
        let recheck =
            |store: &TaskStore| swarm_domain::format_rfc3339_seconds(now(store) + 2 * 86_400);
        let block_as_older_releases_did = |store: &TaskStore, task: TaskId, party: &str| {
            let note = format!(
                "Draft PR #12 is ready.\nWaiting on: Spectrum\nNeeds: the operator release, then her GO on the exact head\nRecheck: {}",
                recheck(store)
            );
            store
                .transition_task_with_note(task, TaskState::Blocked, &note)
                .unwrap();
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE task_waits SET party = ?2 WHERE task_id = ?1",
                    params![task.to_string(), party],
                )
                .unwrap();
        };
        let (store, parked) = active_task("Payments B1");
        block_as_older_releases_did(&store, parked, " queen ");
        assert_eq!(
            store.get_task(parked).unwrap().next_move_owner,
            NextMoveOwner::Blocked,
            "what an earlier release left it: nobody's"
        );
        let vendor = store.create_task("Spectrum outage", "/workspace").unwrap();
        store.transition_task(vendor.id, TaskState::Ready).unwrap();
        let worker = store.get_task(parked).unwrap().assigned_worker_id.unwrap();
        store.assign_task_to_worker(vendor.id, worker).unwrap();
        store.transition_task(vendor.id, TaskState::Active).unwrap();
        store
            .transition_task_with_note(
                vendor.id,
                TaskState::Blocked,
                &format!(
                    "Waiting on: Spectrum\nNeeds: X4 back to Available\nRecheck: {}",
                    recheck(&store)
                ),
            )
            .unwrap();
        let note_before = store.get_task(parked).unwrap().blocked_note;

        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        migrate_queen_waits(&transaction, crate::QUEEN_WAITS_SCHEMA_MARKER).unwrap();
        // An upgrade from before 224 adds the answer column after the rebuild
        // (ADR 0196), so this one does too.
        crate::migrate_operator_wait_answers(&transaction).unwrap();
        transaction.commit().unwrap();
        drop(connection);

        let moved = store.get_task(parked).unwrap();
        let wait = moved.wait.clone().expect("the wait is kept");
        assert_eq!(wait.kind.as_str(), "queen");
        assert_eq!(
            wait.needs,
            "the operator release, then her GO on the exact head"
        );
        assert_eq!((wait.party, wait.resume_at), (None, None));
        assert_eq!(moved.next_move_owner, NextMoveOwner::Queen);
        assert_eq!(moved.blocked_note, note_before, "its words are unchanged");
        let said: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1 AND kind = 'noted'
                 ORDER BY sequence DESC LIMIT 1",
                [parked.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(said.contains("in her queue"), "{said}");
        let outside = store.get_task(vendor.id).unwrap().wait.unwrap();
        assert_eq!(outside.kind, TaskWaitKind::Outside);
        assert_eq!(outside.party.as_deref(), Some("Spectrum"));
        assert!(
            store
                .resume_cleared_waits(i64::MAX / 2)
                .unwrap()
                .resumed
                .iter()
                .all(|resumed| *resumed != parked),
            "it no longer comes back at its old Recheck"
        );
    }
    fn recheck(store: &TaskStore) -> String {
        swarm_domain::format_rfc3339_seconds(now(store) + 2 * 86_400)
    }

    /// Blocks a task on "a tester, through the operator" as releases before
    /// ADR 0210 recorded it: an outside wait, then its party. The form is
    /// refused at block time now.
    fn block_as_older_releases_did(store: &TaskStore, task: TaskId) {
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Waiting on: Tester\nNeeds: the tester's answer on the build\nRecheck: {}",
                    recheck(store)
                ),
            )
            .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_waits SET party = 'A tester, through the operator'
                 WHERE task_id = ?1",
                [task.to_string()],
            )
            .unwrap();
    }

    /// A wait an earlier release took as an outside party although it named
    /// the operator moves to Needs you with its words unchanged. A true
    /// outside party keeps its wait in Waiting on others, and a block the task has
    /// since left stays as history (ADR 0210).
    #[test]
    fn the_migration_brings_waits_the_operator_carries_into_needs_you() {
        let (store, relayed) = active_task("Check the build on a phone");
        block_as_older_releases_did(&store, relayed);
        let before = store.get_task(relayed).unwrap();
        assert_eq!(
            before.lane,
            Some(swarm_domain::BlockedLane::WaitingOnOthers)
        );
        assert!(
            store.operator_waits(0).unwrap().is_empty(),
            "nobody asked them"
        );
        let worker = before.assigned_worker_id.unwrap();
        let start = |title: &str| {
            let task = store.create_task(title, "/workspace").unwrap();
            store.transition_task(task.id, TaskState::Ready).unwrap();
            store.assign_task_to_worker(task.id, worker).unwrap();
            store.transition_task(task.id, TaskState::Active).unwrap();
            task.id
        };
        let vendor = start("Store review");
        store
            .transition_task_with_note(
                vendor,
                TaskState::Blocked,
                &format!(
                    "Waiting on: App Review\nNeeds: the build approved\nRecheck: {}",
                    recheck(&store)
                ),
            )
            .unwrap();
        let left = start("Already back");
        block_as_older_releases_did(&store, left);
        store.transition_task(left, TaskState::Ready).unwrap();
        let history = |store: &TaskStore| -> String {
            store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT kind FROM task_waits WHERE task_id = ?1",
                    [left.to_string()],
                    |row| row.get(0),
                )
                .unwrap()
        };
        assert_eq!(history(&store), "outside");

        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        migrate_relayed_operator_waits(&transaction, crate::RELAYED_WAITS_SCHEMA_MARKER).unwrap();
        transaction.commit().unwrap();
        drop(connection);

        let moved = store.get_task(relayed).unwrap();
        let wait = moved.wait.clone().expect("the wait is kept");
        assert_eq!(wait.kind, TaskWaitKind::OperatorAction);
        assert_eq!(wait.needs, "the tester's answer on the build");
        assert_eq!((wait.party, wait.resume_at), (None, None));
        assert_eq!(moved.next_move_owner, NextMoveOwner::Operator);
        // Still Waiting on, now naming the operator (ADR 0240).
        assert_eq!(moved.lane, Some(swarm_domain::BlockedLane::WaitingOnOthers));
        assert_eq!(
            moved.blocked_note, before.blocked_note,
            "its words are unchanged"
        );
        let asked: Vec<TaskId> = store
            .operator_waits(0)
            .unwrap()
            .iter()
            .map(|wait| wait.task_id)
            .collect();
        assert_eq!(asked, vec![relayed], "it is in Needs you");
        let said: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1 AND kind = 'noted'
                 ORDER BY sequence DESC LIMIT 1",
                [relayed.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            said.contains("\"A tester, through the operator\"") && said.contains("Needs you"),
            "{said}"
        );
        let outside = store.get_task(vendor).unwrap();
        assert_eq!(outside.wait.unwrap().kind, TaskWaitKind::Outside);
        assert_eq!(
            outside.lane,
            Some(swarm_domain::BlockedLane::WaitingOnOthers)
        );
        assert_eq!(history(&store), "outside", "a closed block is history");
        assert!(
            store
                .resume_cleared_waits(i64::MAX / 2)
                .unwrap()
                .resumed
                .iter()
                .all(|resumed| *resumed != relayed),
            "it no longer comes back at its old Recheck"
        );
    }

    fn block_entries(store: &TaskStore, task: TaskId) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM task_activity WHERE task_id = ?1 AND kind = 'state_changed'",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// The operator opened a Scheduled task and could not change it (ADR
    /// 0239). A new date now replaces the old one in place: the task stays
    /// Blocked, its block is not re-entered, and it comes back at the new
    /// time, not the old one.
    #[test]
    fn the_operator_moves_a_scheduled_task_to_a_new_date_in_place() {
        let (store, task) = active_task("Read the export timings");
        let first = now(&store) + 86_400;
        let later = now(&store) + 3 * 86_400;
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Blocked until: {}",
                    swarm_domain::format_rfc3339_seconds(first)
                ),
            )
            .unwrap();
        let entries = block_entries(&store, task);

        let moved = store
            .change_block_wait(
                task,
                &format!(
                    "Blocked until: {}",
                    swarm_domain::format_rfc3339_seconds(later)
                ),
                &TaskActivityActor::operator(),
            )
            .unwrap();
        assert_eq!(moved.state, TaskState::Blocked);
        assert_eq!(moved.blocked_until, Some(later));
        let wait = moved.wait.expect("the new date is the wait");
        assert_eq!(wait.kind, TaskWaitKind::Date);
        assert_eq!(wait.resume_at, Some(later));
        assert_eq!(
            block_entries(&store, task),
            entries,
            "the block is not re-entered"
        );
        let (note, actor): (String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note, actor_kind FROM task_activity WHERE task_id = ?1
                 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(note.starts_with("Changed what this waits on:"), "{note}");
        assert_eq!(actor, "operator");

        assert!(
            store
                .resume_cleared_waits(first)
                .unwrap()
                .resumed
                .is_empty(),
            "the old date no longer brings it back"
        );
        assert_eq!(store.resume_cleared_waits(later).unwrap().resumed, [task]);
    }

    /// A date becomes a wait on someone off the board, with its Recheck, and
    /// the date it had is gone.
    #[test]
    fn the_operator_turns_a_date_into_a_wait_on_someone_off_the_board() {
        let (store, task) = active_task("Ship the phone build");
        let first = now(&store) + 86_400;
        let recheck = now(&store) + 2 * 86_400;
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!(
                    "Blocked until: {}",
                    swarm_domain::format_rfc3339_seconds(first)
                ),
            )
            .unwrap();

        let moved = store
            .change_block_wait(
                task,
                &format!(
                    "Waiting on: App Review\nNeeds: the build approved\nRecheck: {}",
                    swarm_domain::format_rfc3339_seconds(recheck)
                ),
                &TaskActivityActor::operator(),
            )
            .unwrap();
        let wait = moved.wait.expect("it waits on App Review");
        assert_eq!(wait.kind, TaskWaitKind::Outside);
        assert_eq!(wait.party.as_deref(), Some("App Review"));
        assert_eq!(wait.resume_at, Some(recheck));
        assert_eq!(moved.blocked_until, None, "the old date is gone");
    }

    /// Holds a blocked task until `until`, or clears its hold, as Queen does.
    fn hold(store: &TaskStore, task: TaskId, until: Option<i64>) -> swarm_domain::Task {
        store
            .reassess_task_block(
                &swarm_domain::TaskBlockReassessment {
                    task_id: task,
                    expected_activity_sequence: store.list_task_activity(task, 1).unwrap().events
                        [0]
                    .sequence,
                    reason: "The operator's date".into(),
                    evidence: "Their answer, read at its source".into(),
                    not_before: until,
                },
                &TaskActivityActor::operator(),
                now(store),
            )
            .unwrap()
    }

    /// Queen held a task until July on the operator's word, and it came back
    /// in December on its worker's earlier Recheck (2026-12-26). The later of
    /// the two decides, in what the board says and in what brings it back.
    #[test]
    fn a_hold_later_than_the_recheck_keeps_the_task_until_the_hold() {
        let (store, task) = active_task("Switch the sweep on before the season");
        block_on_app_review(&store, task, "the build approved");
        let recheck = store.get_task(task).unwrap().wait.unwrap().resume_at;
        let recheck = recheck.expect("an outside wait has a Recheck");
        let until = recheck + 180 * 86_400;

        let held = hold(&store, task, Some(until)).wait.unwrap();
        assert_eq!((held.resume_at, held.cleared), (Some(until), false));
        assert_eq!(held.party.as_deref(), Some("App Review"));
        for early in [recheck, until - 1] {
            assert!(
                store
                    .resume_cleared_waits(early)
                    .unwrap()
                    .resumed
                    .is_empty(),
                "it comes back before its hold"
            );
        }
        assert_eq!(store.resume_cleared_waits(until).unwrap().resumed, [task]);
    }

    /// A hold earlier than the Recheck brings nothing back sooner, and
    /// clearing a hold gives the Recheck back.
    #[test]
    fn an_earlier_or_cleared_hold_leaves_the_recheck_as_it_was() {
        let (store, task) = active_task("Switch the sweep on before the season");
        block_on_app_review(&store, task, "the build approved");
        let recheck = store.get_task(task).unwrap().wait.unwrap().resume_at;

        let earlier = hold(&store, task, Some(now(&store) + 60));
        assert_eq!(earlier.wait.unwrap().resume_at, recheck);
        hold(&store, task, recheck.map(|at| at + 86_400));
        let cleared = hold(&store, task, None);
        assert_eq!(cleared.state, TaskState::Blocked);
        assert_eq!(cleared.wait.unwrap().resume_at, recheck);
        assert_eq!(
            store
                .resume_cleared_waits(recheck.unwrap())
                .unwrap()
                .resumed,
            [task]
        );
    }

    /// The operator's answer for a silent party brings the task back now,
    /// whatever hold it had.
    #[test]
    fn an_answer_for_a_silent_party_ends_a_hold() {
        let (store, task) = active_task("Ship the store build");
        block_on_app_review(&store, task, "the build approved");
        for _ in 0..3 {
            recheck_finds_nothing(&store, task);
            block_on_app_review(&store, task, "the build approved");
        }
        hold(&store, task, Some(now(&store) + 90 * 86_400));
        store
            .answer_operator_wait(task, "They approved it this morning.", now(&store))
            .unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
    }

    /// Only a Blocked task has a wait to change, and the change has to name
    /// one. Each refusal says what works and changes nothing.
    #[test]
    fn a_wait_change_is_refused_off_blocked_and_without_a_wait() {
        let (store, task) = active_task("Spectrum outage");
        let at = swarm_domain::format_rfc3339_seconds(now(&store) + 86_400);
        let operator = TaskActivityActor::operator();
        let refused = store
            .change_block_wait(task, &format!("Blocked until: {at}"), &operator)
            .unwrap_err();
        assert!(
            matches!(&refused, TaskStoreError::InvalidTaskWait(why) if why.contains("is active")),
            "{refused}"
        );

        store
            .transition_task_with_note(task, TaskState::Blocked, &format!("Blocked until: {at}"))
            .unwrap();
        let before = store.get_task(task).unwrap();
        for note in [
            "Just a reason, no wait.".to_owned(),
            format!(
                "Blocked until: {}",
                swarm_domain::format_rfc3339_seconds(now(&store) + 60 * 86_400)
            ),
            "Waiting on: App Review\nNeeds: the build approved".to_owned(),
        ] {
            let refused = store.change_block_wait(task, &note, &operator).unwrap_err();
            assert!(
                matches!(refused, TaskStoreError::InvalidTaskWait(_)),
                "{note}: {refused}"
            );
        }
        let after = store.get_task(task).unwrap();
        assert_eq!(after.wait, before.wait);
        assert_eq!(after.blocked_until, before.blocked_until);
    }
}
