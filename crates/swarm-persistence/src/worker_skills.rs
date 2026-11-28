//! Which of Swarm's own skills the operator turned off for this Hive
//! (ADR 0191), and what each worker's launch carried of that choice.
//!
//! A skill is on unless the operator turns it off, so a skill a later release
//! adds reaches every session it serves without anyone choosing it. A row
//! keeps its name after the skill is turned back on, so the newest change is
//! still dated: a session from before launches recorded this is judged by that
//! date (ADR 0132).
//!
//! The rows are bounded by the skills Swarm ships: the API refuses a name that
//! is not one of them before it reaches this store.

use std::collections::BTreeSet;

use rusqlite::{Connection, params};
use swarm_domain::ControlRoomEventKind;

use crate::{TaskStore, TaskStoreError, insert_control_room_event};

pub(crate) fn migrate_worker_skills(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS worker_skill_settings (
             name TEXT PRIMARY KEY CHECK (length(name) BETWEEN 1 AND 64),
             enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
             updated_at INTEGER NOT NULL
         );",
    )?;
    // The names of the skills this worker's role is offered that were off
    // when it started, sorted and joined by commas. NULL is a launch that
    // recorded nothing of them.
    crate::add_column_once(
        transaction,
        "worker_launch_choices",
        "swarm_skills_off",
        "TEXT",
        version,
    )
}

/// The names of the skills the operator turned off.
pub(crate) fn disabled(connection: &Connection) -> Result<BTreeSet<String>, TaskStoreError> {
    let mut statement =
        connection.prepare("SELECT name FROM worker_skill_settings WHERE enabled = 0")?;
    let names = statement.query_map([], |row| row.get::<_, String>(0))?;
    Ok(names.collect::<Result<BTreeSet<_>, _>>()?)
}

/// When the operator last turned any skill on or off, if ever.
pub(crate) fn last_changed(connection: &Connection) -> Result<Option<i64>, TaskStoreError> {
    Ok(connection.query_row(
        "SELECT MAX(updated_at) FROM worker_skill_settings",
        [],
        |row| row.get::<_, Option<i64>>(0),
    )?)
}

impl TaskStore {
    /// The names of Swarm's skills the operator turned off for this Hive.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn disabled_worker_skills(&self) -> Result<BTreeSet<String>, TaskStoreError> {
        let connection = self.connection()?;
        disabled(&connection)
    }

    /// The operator turning one of Swarm's skills on or off for this Hive.
    /// Each worker takes it when it next starts. Returns whether the skill is
    /// now on.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn set_worker_skill_enabled(
        &self,
        name: &str,
        enabled_now: bool,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if disabled(&transaction)?.contains(name) == enabled_now {
            transaction.execute(
                "INSERT INTO worker_skill_settings (name, enabled, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(name) DO UPDATE SET
                     enabled = excluded.enabled, updated_at = excluded.updated_at",
                params![name, enabled_now, now],
            )?;
            insert_control_room_event(&transaction, ControlRoomEventKind::RuntimeChanged)?;
        }
        let enabled = !disabled(&transaction)?.contains(name);
        transaction.commit()?;
        Ok(enabled)
    }
}

#[cfg(test)]
mod tests {
    use crate::TaskStore;

    #[test]
    fn a_skill_is_on_until_the_operator_turns_it_off() {
        let store = TaskStore::in_memory().unwrap();
        assert!(store.disabled_worker_skills().unwrap().is_empty());

        assert!(!store.set_worker_skill_enabled("task", false, 10).unwrap());
        assert_eq!(
            store
                .disabled_worker_skills()
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            ["task"]
        );

        assert!(store.set_worker_skill_enabled("task", true, 20).unwrap());
        assert!(store.disabled_worker_skills().unwrap().is_empty());
    }

    /// Turning a skill back on keeps the date it changed, which is what judges
    /// a session that started before launches recorded the skills.
    #[test]
    fn the_newest_change_stays_dated_after_a_skill_is_turned_back_on() {
        let store = TaskStore::in_memory().unwrap();
        let connection = store.connection().unwrap();
        assert_eq!(super::last_changed(&connection).unwrap(), None);
        drop(connection);

        store.set_worker_skill_enabled("task", false, 10).unwrap();
        store.set_worker_skill_enabled("task", true, 20).unwrap();
        // Asking for what is already so changes nothing, its date included.
        store.set_worker_skill_enabled("task", true, 30).unwrap();

        let connection = store.connection().unwrap();
        assert_eq!(super::last_changed(&connection).unwrap(), Some(20));
    }
}
