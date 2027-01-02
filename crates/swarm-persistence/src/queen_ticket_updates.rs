//! The tables of a retired feature: Queen posting a drafted ticket reply
//! herself (ADR 0258). Only the operator posts what other people read now
//! (ADR 0364), so nothing reads or writes these. They stay because every Hive
//! has them and the migrations run in order; what she posted is in each task's
//! activity.

use rusqlite::Transaction;

pub(crate) fn migrate_queen_ticket_updates(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS queen_ticket_update_settings (
             singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
             enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
             updated_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS queen_ticket_updates (
             comment_id TEXT PRIMARY KEY,
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             kind TEXT NOT NULL CHECK (kind IN ('done', 'deployed', 'needs_information')),
             checked TEXT NOT NULL,
             posted_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS queen_ticket_updates_by_time
             ON queen_ticket_updates(posted_at);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}
