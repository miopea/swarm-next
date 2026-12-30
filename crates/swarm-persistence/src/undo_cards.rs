//! The undo of an approved release is Queen's to answer (ADR 0354).
//!
//! A worker files the way back beside the release it is about to run. Its card
//! names the release's card, and Swarm holds the two together: Queen may not
//! hand it to the operator on a ruling that keeps production with them, and
//! its grant runs nothing until that release has run. The operator approved
//! the release; going back to what was live just before it asks nothing new.
//!
//! What the command does is still Queen's to read. Swarm cannot tell a swap
//! back from a new fix by its text.

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use swarm_domain::DecisionRequestId;

use crate::{TaskStore, TaskStoreError};

pub(crate) fn migrate_undo_cards(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS undo_cards (
             decision_id TEXT PRIMARY KEY REFERENCES decision_requests(id) ON DELETE CASCADE,
             release_id TEXT NOT NULL REFERENCES decision_requests(id) ON DELETE CASCADE,
             CHECK (decision_id <> release_id)
         );
         CREATE INDEX IF NOT EXISTS undo_cards_by_release ON undo_cards(release_id);",
    )?;
    // What the operator said, beside the wording their order card saves. NULL on
    // every card already filed: none carried it.
    crate::add_column_once(transaction, "operator_order_cards", "said", "TEXT", version)?;
    transaction.pragma_update(None, "user_version", version)
}

/// Whether the card's grant aliased `g` may run as far as its release goes:
/// it is no undo, or the release it undoes has run and nothing newer has.
///
/// Newer is a later release of the same repository that filed an undo of its
/// own and has not itself been undone. Going back past one would take down
/// work nobody asked to undo.
pub(crate) const UNDO_MAY_RUN: &str = "NOT EXISTS (
    SELECT 1 FROM undo_cards tied WHERE tied.decision_id = g.decision_id
      AND NOT EXISTS (
          SELECT 1 FROM decision_command_grants released
          WHERE released.decision_id = tied.release_id AND released.consumed_at IS NOT NULL
            AND NOT EXISTS (
                SELECT 1 FROM undo_cards later
                JOIN decision_command_grants newer ON newer.decision_id = later.release_id
                JOIN worker_profiles newer_worker ON newer_worker.id = newer.worker_id
                JOIN worker_profiles this_worker ON this_worker.id = released.worker_id
                WHERE later.release_id <> tied.release_id
                  AND newer_worker.repository = this_worker.repository
                  AND newer.consumed_at > released.consumed_at
                  AND NOT EXISTS (
                      SELECT 1 FROM undo_cards way_back
                      JOIN decision_command_grants back ON back.decision_id = way_back.decision_id
                      WHERE way_back.release_id = later.release_id
                        AND back.consumed_at IS NOT NULL))))";

/// Ties the undo card `undo` to the release card it undoes, in the
/// transaction that files it.
///
/// # Errors
/// `UndoCardRefused` says why `release` is not a release this undo can name.
pub(crate) fn tie(
    transaction: &Transaction<'_>,
    undo: DecisionRequestId,
    release: DecisionRequestId,
) -> Result<(), TaskStoreError> {
    let facts = transaction
        .query_row(
            "SELECT release.requested_command IS NOT NULL,
                    release.requesting_worker_id = undo.requesting_worker_id
                        AND release.task_id IS NOT NULL AND release.task_id = undo.task_id,
                    release.state = 'pending' OR EXISTS (
                        SELECT 1 FROM decision_command_grants g WHERE g.decision_id = release.id),
                    EXISTS (SELECT 1 FROM undo_cards u WHERE u.decision_id = release.id),
                    EXISTS (SELECT 1 FROM undo_cards u
                            JOIN decision_requests other ON other.id = u.decision_id
                            LEFT JOIN decision_command_grants g ON g.decision_id = other.id
                            WHERE u.release_id = release.id
                              AND (other.state = 'pending' OR g.consumed_at IS NOT NULL))
             FROM decision_requests release, decision_requests undo
             WHERE release.id = ?1 AND undo.id = ?2 AND release.hive_id = undo.hive_id",
            params![release.to_string(), undo.to_string()],
            |row| {
                Ok([
                    row.get::<_, bool>(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ])
            },
        )
        .optional()?;
    let refused = match facts {
        None | Some([false, ..]) => {
            "undo_of names no command card in this Hive. Give the full id of the card that asks to run the release"
        }
        Some([_, false, ..]) => {
            "undo_of names a card you did not file on this task. An undo names the release card its own worker filed on the same task"
        }
        Some([_, _, false, ..]) => {
            "undo_of names a release that was not approved, so there is nothing to undo"
        }
        Some([_, _, _, true, _]) => "undo_of names a card that is itself an undo. Name the release",
        Some([.., true]) => {
            "that release already has an undo card, waiting or already run. Withdraw the waiting one to replace it; if its undo has run, ask for this command as an ordinary card"
        }
        Some([true, true, true, false, false]) => {
            transaction.execute(
                "INSERT INTO undo_cards (decision_id, release_id) VALUES (?1, ?2)",
                params![undo.to_string(), release.to_string()],
            )?;
            return Ok(());
        }
    };
    Err(TaskStoreError::UndoCardRefused(refused))
}

/// The release card that the card `id` undoes, when it is an undo.
pub(crate) fn release_of(
    connection: &Connection,
    id: DecisionRequestId,
) -> Result<Option<DecisionRequestId>, TaskStoreError> {
    connection
        .query_row(
            "SELECT release_id FROM undo_cards WHERE decision_id = ?1",
            [id.to_string()],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .map(|release| {
            release
                .parse()
                .map_err(|_| TaskStoreError::IntegrityFailure("undo card".to_owned()))
        })
        .transpose()
}

impl TaskStore {
    /// The release card that the card `id` undoes, when it is an undo.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn undoes_release(
        &self,
        id: DecisionRequestId,
    ) -> Result<Option<DecisionRequestId>, TaskStoreError> {
        release_of(&*self.connection()?, id)
    }
}
