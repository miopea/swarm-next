//! Images the operator sends with an answer to what a task waits on them for
//! (ADR 0335).
//!
//! A wait has no request to hang an image on, so its images are kept by the
//! task and the block the answer cleared. Everything else is ADR 0174's: the
//! files share one private directory, one set of limits and one retention with
//! the images of requests, and a row is written only inside the transaction
//! that records the answer.
use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::TaskId;

use crate::{NewDecisionImage, TaskStore, TaskStoreError};

/// An image the operator sent with an answer to a wait.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WaitImage {
    pub id: uuid::Uuid,
    pub media_type: String,
    pub byte_len: u64,
    pub attached_at: i64,
}

pub(crate) fn migrate_wait_images(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_wait_images (
             id TEXT PRIMARY KEY CHECK (length(id) = 36),
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             block_sequence INTEGER NOT NULL,
             position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 3),
             media_type TEXT NOT NULL CHECK (
                 media_type IN ('image/png','image/jpeg','image/gif','image/webp')
             ),
             byte_len INTEGER NOT NULL CHECK (byte_len BETWEEN 1 AND 3932160),
             attached_at INTEGER NOT NULL CHECK (attached_at >= 0)
         );
         CREATE INDEX IF NOT EXISTS task_wait_images_by_task
             ON task_wait_images(task_id, block_sequence, position);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Records `images` as sent with the answer that cleared `block` of `task`,
/// inside the caller's transaction.
pub(crate) fn attach(
    transaction: &Transaction<'_>,
    task: TaskId,
    block: i64,
    images: &[NewDecisionImage],
    now: i64,
) -> Result<(), TaskStoreError> {
    if images.is_empty() {
        return Ok(());
    }
    crate::decision_images::make_room(transaction, images, now)?;
    for (position, image) in images.iter().enumerate() {
        transaction.execute(
            "INSERT INTO task_wait_images
                 (id, task_id, block_sequence, position, media_type, byte_len, attached_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                image.id.to_string(),
                task.to_string(),
                block,
                position,
                image.media_type,
                image.byte_len,
                now,
            ],
        )?;
    }
    Ok(())
}

/// The history line's last words when an answer came with images, so whoever
/// reads the task later knows there is something to see.
pub(crate) fn history_words(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => "\nSent with 1 screenshot, which swarm_read_decision_image shows.".into(),
        count => {
            format!("\nSent with {count} screenshots, which swarm_read_decision_image shows.")
        }
    }
}

/// An answer closes its wait as it is given, so its images' age is the answer's.
pub(crate) fn prune_expired(transaction: &Transaction<'_>, before: i64) -> rusqlite::Result<usize> {
    transaction.execute(
        "DELETE FROM task_wait_images WHERE attached_at < ?1",
        [before],
    )
}

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WaitImage> {
    Ok(WaitImage {
        id: row.get::<_, String>(0)?.parse().map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                "not a valid identifier".into(),
            )
        })?,
        media_type: row.get(1)?,
        byte_len: row.get(2)?,
        attached_at: row.get(3)?,
    })
}

impl TaskStore {
    /// Every image sent with the operator's answers to this task's waits,
    /// oldest answer first.
    ///
    /// # Errors
    /// Returns an error when the query fails or a row is damaged.
    pub fn wait_images(&self, task: TaskId) -> Result<Vec<WaitImage>, TaskStoreError> {
        let connection = self.connection()?;
        let mut query = connection.prepare(
            "SELECT id, media_type, byte_len, attached_at FROM task_wait_images
             WHERE task_id = ?1 ORDER BY block_sequence, position",
        )?;
        let images = query
            .query_map([task.to_string()], from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(images)
    }

    /// One image, only as part of the task whose wait it answered.
    ///
    /// # Errors
    /// Returns an error when the query fails or the row is damaged.
    pub fn wait_image(
        &self,
        task: TaskId,
        image: uuid::Uuid,
    ) -> Result<Option<WaitImage>, TaskStoreError> {
        let connection = self.connection()?;
        Ok(connection
            .query_row(
                "SELECT id, media_type, byte_len, attached_at FROM task_wait_images
                 WHERE id = ?1 AND task_id = ?2",
                params![image.to_string(), task.to_string()],
                from_row,
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests;
