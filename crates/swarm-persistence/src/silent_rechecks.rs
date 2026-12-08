//! Three unanswered Rechecks on one wait off the board come to the operator
//! (ADR 0221).
//!
//! A Recheck is unanswered when the worker blocks again on the same party and
//! the same need. The third raises one item in Needs you, on the block that
//! made it, and each later block of the same wait carries it until the
//! operator presses Done or answers. After that the count starts again. The
//! item is listed only while its task is still blocked on that block, so a
//! task that leaves the wait takes it off the page.

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::TaskId;

use crate::TaskStoreError;

/// How many unanswered Rechecks raise the item.
pub(crate) const UNANSWERED_RECHECKS: i64 = 3;
/// How far back one block's count reads. A run this long is far past the
/// point where the item was raised, so nothing older can change the answer.
const MAX_RUN_READ: i64 = 64;

pub(crate) fn migrate_silent_rechecks(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS silent_rechecks (
             task_id TEXT NOT NULL,
             block_sequence INTEGER NOT NULL,
             rechecks INTEGER NOT NULL CHECK (rechecks >= 3),
             waiting_since INTEGER NOT NULL,
             raised_at INTEGER NOT NULL CHECK (raised_at >= waiting_since),
             done_at INTEGER,
             answer TEXT CHECK (answer IS NULL
                 OR (done_at IS NOT NULL AND length(answer) BETWEEN 1 AND 4000)),
             PRIMARY KEY (task_id, block_sequence),
             FOREIGN KEY (task_id, block_sequence)
                 REFERENCES task_waits(task_id, block_sequence) ON DELETE CASCADE
         );",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// A party or need as two blocks are compared: case, spacing and a closing
/// full stop do not make a different wait.
fn same_wait_key(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .to_lowercase()
}

/// After an outside wait is recorded for `block_sequence`, raises the item on
/// it when this block is the third unanswered Recheck, or carries an item an
/// earlier block of the same wait raised and nobody has cleared.
pub(crate) fn note_outside_block(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    block_sequence: i64,
    party: &str,
    needs: &str,
) -> Result<(), TaskStoreError> {
    // Newest first: each earlier block, its wait, and the item it carried.
    type Earlier = (
        String,
        Option<String>,
        String,
        i64,
        Option<i64>,
        Option<i64>,
        Option<i64>,
    );
    let (party, needs) = (same_wait_key(party), same_wait_key(needs));
    let earlier: Vec<Earlier> = {
        let mut statement = transaction.prepare(
            "SELECT w.kind, w.party, w.needs, w.created_at,
                    item.rechecks, item.waiting_since, item.done_at
             FROM task_waits w
             LEFT JOIN silent_rechecks item
               ON item.task_id = w.task_id AND item.block_sequence = w.block_sequence
             WHERE w.task_id = ?1 AND w.block_sequence < ?2
             ORDER BY w.block_sequence DESC LIMIT ?3",
        )?;
        statement
            .query_map(
                params![task_id.to_string(), block_sequence, MAX_RUN_READ],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                    ))
                },
            )?
            .collect::<Result<_, _>>()?
    };
    let mut unanswered = 0;
    let mut waiting_since = None;
    for (kind, earlier_party, earlier_needs, created_at, rechecks, since, done_at) in earlier {
        let same = kind == "outside"
            && earlier_party.as_deref().map(same_wait_key).as_deref() == Some(party.as_str())
            && same_wait_key(&earlier_needs) == needs;
        // A different wait ends the run.
        if !same {
            break;
        }
        unanswered += 1;
        waiting_since = Some(created_at);
        // The block the operator cleared counts, since its Recheck came
        // after Done, and nothing before it does.
        if done_at.is_some() {
            break;
        }
        // An item nobody cleared goes on with this block.
        if let (Some(rechecks), Some(since)) = (rechecks, since) {
            return raise(
                transaction,
                task_id,
                block_sequence,
                rechecks + unanswered,
                since,
            );
        }
    }
    match waiting_since {
        Some(since) if unanswered >= UNANSWERED_RECHECKS => {
            raise(transaction, task_id, block_sequence, unanswered, since)
        }
        _ => Ok(()),
    }
}

fn raise(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    block_sequence: i64,
    rechecks: i64,
    waiting_since: i64,
) -> Result<(), TaskStoreError> {
    // The wait's own clock, as `record_block_wait` stamps it.
    transaction.execute(
        "INSERT INTO silent_rechecks (task_id, block_sequence, rechecks, waiting_since, raised_at)
         VALUES (?1, ?2, ?3, ?4, MAX(unixepoch(), ?4))",
        params![task_id.to_string(), block_sequence, rechecks, waiting_since],
    )?;
    Ok(())
}

/// Clears the item on a task's current block, with the operator's answer if
/// they gave one. Returns the party and need it was about, or none when the
/// task's current block carries no open item.
pub(crate) fn clear(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    block_sequence: i64,
    answer: Option<&str>,
    now: i64,
) -> Result<Option<(String, String, i64)>, TaskStoreError> {
    let changed = transaction.execute(
        "UPDATE silent_rechecks SET done_at = ?3, answer = ?4
         WHERE task_id = ?1 AND block_sequence = ?2 AND done_at IS NULL",
        params![task_id.to_string(), block_sequence, now, answer],
    )?;
    if changed == 0 {
        return Ok(None);
    }
    Ok(transaction
        .query_row(
            "SELECT w.party, w.needs, item.rechecks FROM task_waits w
             JOIN silent_rechecks item
               ON item.task_id = w.task_id AND item.block_sequence = w.block_sequence
             WHERE w.task_id = ?1 AND w.block_sequence = ?2",
            params![task_id.to_string(), block_sequence],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    row.get(1)?,
                    row.get(2)?,
                ))
            },
        )
        .optional()?)
}

/// The note a task returns with when the operator answered for a party that
/// had not.
pub(crate) fn answered_return_note(party: Option<&str>, needs: &str, answer: &str) -> String {
    let said = if answer.chars().count() <= crate::MAX_QUOTED_OPERATOR_WAIT_ANSWER_CHARS {
        format!("the operator answered for them: \"{answer}\"")
    } else {
        "the operator answered for them, at length: their answer is the history line just \
         before this one"
            .to_owned()
    };
    format!(
        "Came back: {} had not answered \"{needs}\", and {said}. Go on from their answer.",
        party.unwrap_or("an outside party")
    )
}
