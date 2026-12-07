//! The write Swarm made to a terminal and never saw it draw (ADR 0212).
//!
//! A terminal that stops drawing still looks like a resting prompt, because
//! its last frame is one. Every write sent into it then waits unread, and when
//! it draws again they arrive in the prompt together, where no single marker
//! matches them and every later delivery holds behind them. So the first such
//! write is kept here, nothing more is written to that terminal until it draws
//! past it, and once it has, the write is found in the prompt by its marker.
use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::WorkerSessionId;

use crate::{TaskStore, TaskStoreError};

/// Longer than any marker coordination writes, which is an id or two.
const MAX_MARKER_BYTES: usize = 512;

pub(super) fn migrate(tx: &Transaction<'_>, version: i64) -> rusqlite::Result<()> {
    crate::add_column_once(
        tx,
        "worker_sessions",
        "undrawn_write_marker",
        &format!(
            "TEXT CHECK (undrawn_write_marker IS NULL
                 OR length(CAST(undrawn_write_marker AS BLOB)) BETWEEN 1 AND {MAX_MARKER_BYTES})"
        ),
        version,
    )?;
    crate::add_column_once(
        tx,
        "worker_sessions",
        "undrawn_write_sequence",
        "INTEGER CHECK ((undrawn_write_sequence IS NULL) = (undrawn_write_marker IS NULL)
             AND (undrawn_write_sequence IS NULL OR undrawn_write_sequence >= 0))",
        version,
    )
}

/// A write a terminal never drew: one the host acknowledged, or one it did not
/// answer in time and goes on to write (ADR 0217).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UndrawnWrite {
    /// The marker the write carried, which is how the prompt shows it.
    pub marker: String,
    /// The terminal's output sequence before the write. Until the terminal
    /// draws past it, nothing has read the write.
    pub sequence: u64,
}

impl UndrawnWrite {
    /// None for a marker no prompt could show, so nothing is kept for it.
    #[must_use]
    pub fn new(marker: &[u8], sequence: u64) -> Option<Self> {
        let marker = std::str::from_utf8(marker).ok()?;
        (!marker.is_empty() && marker.len() <= MAX_MARKER_BYTES).then(|| Self {
            marker: marker.to_owned(),
            sequence,
        })
    }
}

fn sequence_column(sequence: u64) -> Result<i64, TaskStoreError> {
    i64::try_from(sequence).map_err(|_| TaskStoreError::Sql(rusqlite::Error::InvalidQuery))
}

impl TaskStore {
    /// The write this live session was left holding, if one is.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn undrawn_write(
        &self,
        session_id: WorkerSessionId,
    ) -> Result<Option<UndrawnWrite>, TaskStoreError> {
        let connection = self.connection()?;
        let row: Option<(Option<String>, Option<i64>)> = connection
            .query_row(
                "SELECT undrawn_write_marker, undrawn_write_sequence FROM worker_sessions
                 WHERE session_id = ?1 AND ended_at IS NULL",
                [session_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((Some(marker), Some(sequence))) => u64::try_from(sequence)
                .ok()
                .map(|sequence| UndrawnWrite { marker, sequence }),
            _ => None,
        })
    }

    /// Keeps a write the terminal never drew. The first one
    /// stands: nothing else is written there until the terminal draws, so a
    /// second can only come from a race, and the first is the one in front.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn record_undrawn_write(
        &self,
        session_id: WorkerSessionId,
        write: &UndrawnWrite,
    ) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        Ok(connection.execute(
            "UPDATE worker_sessions
             SET undrawn_write_marker = ?2, undrawn_write_sequence = ?3
             WHERE session_id = ?1 AND ended_at IS NULL AND undrawn_write_marker IS NULL",
            params![
                session_id.to_string(),
                write.marker,
                sequence_column(write.sequence)?
            ],
        )? == 1)
    }

    /// Lets go of exactly this write, once the terminal has drawn past it.
    /// Compared whole, so it never lets go of a different one.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn clear_undrawn_write(
        &self,
        session_id: WorkerSessionId,
        write: &UndrawnWrite,
    ) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        Ok(connection.execute(
            "UPDATE worker_sessions
             SET undrawn_write_marker = NULL, undrawn_write_sequence = NULL
             WHERE session_id = ?1 AND undrawn_write_marker = ?2
               AND undrawn_write_sequence = ?3",
            params![
                session_id.to_string(),
                write.marker,
                sequence_column(write.sequence)?
            ],
        )? == 1)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::ProviderKind;

    use super::*;

    fn live_session(store: &TaskStore) -> WorkerSessionId {
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        session
    }

    #[test]
    fn an_undrawn_write_is_kept_until_exactly_it_is_let_go() {
        let store = TaskStore::in_memory().unwrap();
        let session = live_session(&store);
        assert_eq!(store.undrawn_write(session).unwrap(), None);

        let first = UndrawnWrite::new(b"[Swarm delivery first]", 16_822).unwrap();
        assert!(store.record_undrawn_write(session, &first).unwrap());
        // The first stands: a later one cannot replace the write in front.
        let second = UndrawnWrite::new(b"[Swarm delivery second]", 16_830).unwrap();
        assert!(!store.record_undrawn_write(session, &second).unwrap());
        assert_eq!(store.undrawn_write(session).unwrap(), Some(first.clone()));

        // Only the same write lets it go.
        assert!(!store.clear_undrawn_write(session, &second).unwrap());
        assert_eq!(store.undrawn_write(session).unwrap(), Some(first.clone()));
        assert!(store.clear_undrawn_write(session, &first).unwrap());
        assert_eq!(store.undrawn_write(session).unwrap(), None);
        assert!(store.record_undrawn_write(session, &second).unwrap());
        assert_eq!(store.undrawn_write(session).unwrap(), Some(second));
    }

    #[test]
    fn an_ended_session_holds_no_undrawn_write() {
        let store = TaskStore::in_memory().unwrap();
        let session = live_session(&store);
        let write = UndrawnWrite::new(b"marker", 3).unwrap();
        assert!(store.record_undrawn_write(session, &write).unwrap());
        assert!(store.release_worker_session(session).unwrap());
        assert_eq!(store.undrawn_write(session).unwrap(), None);
        assert!(!store.record_undrawn_write(session, &write).unwrap());
    }

    #[test]
    fn a_marker_no_prompt_could_show_is_not_kept() {
        assert_eq!(UndrawnWrite::new(b"", 1), None);
        assert_eq!(UndrawnWrite::new(&[0xff, 0xfe], 1), None);
        assert_eq!(UndrawnWrite::new(&[b'x'; MAX_MARKER_BYTES + 1], 1), None);
        assert!(UndrawnWrite::new(&[b'x'; MAX_MARKER_BYTES], 1).is_some());
    }

    #[test]
    fn the_columns_refuse_half_a_record() {
        let store = TaskStore::in_memory().unwrap();
        let session = live_session(&store);
        let connection = store.connection().unwrap();
        let half = connection.execute(
            "UPDATE worker_sessions SET undrawn_write_marker = 'm' WHERE session_id = ?1",
            [session.to_string()],
        );
        assert!(half.is_err(), "a marker without its sequence is refused");
        let negative = connection.execute(
            "UPDATE worker_sessions SET undrawn_write_marker = 'm', undrawn_write_sequence = -1
             WHERE session_id = ?1",
            [session.to_string()],
        );
        assert!(negative.is_err(), "a negative sequence is refused");
    }
}
