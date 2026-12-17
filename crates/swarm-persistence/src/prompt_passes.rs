//! The permission prompts the operator lets pass without asking them, and how
//! many have (ADR 0276).
//!
//! Every kind is off until the operator turns it on. A worker asks at each
//! prompt, so turning one off holds from the next prompt on, without a restart.

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use swarm_domain::{ControlRoomEventKind, PromptAnswerId, PromptPassKind, WorkerId};

use crate::{TaskStore, TaskStoreError, insert_control_room_event};

/// How long a record is kept, as a prompt answered no is.
const KEPT_SECONDS: i64 = 30 * 24 * 60 * 60;
/// The most records kept, whatever their age.
const KEPT_ROWS: i64 = 5_000;
/// How far back the count beside each switch looks.
const COUNTED_SECONDS: i64 = 7 * 24 * 60 * 60;

pub(crate) fn migrate_prompt_passes(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS prompt_pass_settings (
             kind TEXT PRIMARY KEY,
             enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
             updated_at INTEGER NOT NULL
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS passed_prompts (
             sequence INTEGER PRIMARY KEY AUTOINCREMENT,
             id TEXT NOT NULL UNIQUE,
             worker_id TEXT NOT NULL REFERENCES worker_profiles(id) ON DELETE CASCADE,
             kind TEXT NOT NULL,
             tool TEXT NOT NULL,
             passed_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS passed_prompts_passed ON passed_prompts(passed_at);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// One kind of prompt, whether the operator lets it pass, and how many did
/// lately.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PromptPass {
    pub kind: PromptPassKind,
    pub enabled: bool,
    /// In the last seven days, whether or not it is on now.
    pub passed_lately: i64,
}

fn enabled(connection: &Connection, kind: PromptPassKind) -> Result<bool, TaskStoreError> {
    Ok(connection
        .query_row(
            "SELECT enabled FROM prompt_pass_settings WHERE kind = ?1",
            [kind.as_str()],
            |row| row.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false))
}

impl TaskStore {
    /// Every kind of prompt the operator may let pass, with its switch.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn prompt_passes(&self, now: i64) -> Result<Vec<PromptPass>, TaskStoreError> {
        let connection = self.connection()?;
        PromptPassKind::ALL
            .into_iter()
            .map(|kind| {
                Ok(PromptPass {
                    kind,
                    enabled: enabled(&connection, kind)?,
                    passed_lately: connection.query_row(
                        "SELECT COUNT(*) FROM passed_prompts WHERE kind = ?1 AND passed_at >= ?2",
                        params![kind.as_str(), now - COUNTED_SECONDS],
                        |row| row.get(0),
                    )?,
                })
            })
            .collect()
    }

    /// The operator letting one kind of prompt pass, or asking for it again.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn set_prompt_pass(
        &self,
        kind: PromptPassKind,
        enabled_now: bool,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if enabled(&transaction, kind)? != enabled_now {
            transaction.execute(
                "INSERT INTO prompt_pass_settings (kind, enabled, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(kind) DO UPDATE SET
                     enabled = excluded.enabled, updated_at = excluded.updated_at",
                params![kind.as_str(), enabled_now, now],
            )?;
            insert_control_room_event(&transaction, ControlRoomEventKind::RuntimeChanged)?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Whether this worker's prompt passes without asking the operator, and the
    /// record of it when it does. `tool` is the name Swarm shows for the prompt.
    /// Asking about the same prompt again is recorded once.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn prompt_passes_unasked(
        &self,
        id: PromptAnswerId,
        worker_id: WorkerId,
        tool: &str,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let Some(kind) = PromptPassKind::of_prompt(tool) else {
            return Ok(false);
        };
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if !enabled(&transaction, kind)? {
            return Ok(false);
        }
        transaction.execute(
            "INSERT INTO passed_prompts (id, worker_id, kind, tool, passed_at)
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(id) DO NOTHING",
            params![
                id.to_string(),
                worker_id.to_string(),
                kind.as_str(),
                tool,
                now
            ],
        )?;
        transaction.execute(
            "DELETE FROM passed_prompts
             WHERE passed_at < ?1
                OR sequence <= (SELECT sequence FROM passed_prompts
                                ORDER BY sequence DESC LIMIT 1 OFFSET ?2)",
            params![now - KEPT_SECONDS, KEPT_ROWS],
        )?;
        transaction.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{PromptAnswerId, PromptPassKind, ProviderKind, WorkerId};

    use crate::TaskStore;

    fn store_with_worker() -> (TaskStore, WorkerId) {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Wren",
                ProviderKind::ClaudeCode,
                "/workspace/wren",
                false,
                1,
            )
            .unwrap()
            .id;
        (store, worker)
    }

    fn passed_lately(store: &TaskStore, now: i64) -> Vec<(bool, i64)> {
        store
            .prompt_passes(now)
            .unwrap()
            .iter()
            .map(|pass| (pass.enabled, pass.passed_lately))
            .collect()
    }

    #[test]
    fn nothing_passes_until_the_operator_turns_its_own_kind_on() {
        let (store, worker) = store_with_worker();
        let passes = |tool: &str, now: i64| {
            store
                .prompt_passes_unasked(PromptAnswerId::new(), worker, tool, now)
                .unwrap()
        };
        assert!(!passes("Bash", 10));

        store
            .set_prompt_pass(PromptPassKind::ReadOnlyCommands, true, 20)
            .unwrap();
        assert!(passes("Bash", 30));
        assert!(passes("Bash", 31));
        for asks in ["Artifact (read)", "Artifact (list)", "Artifact", "Write"] {
            assert!(!passes(asks, 32), "{asks}");
        }
        assert_eq!(passed_lately(&store, 40), [(true, 2)]);

        // Off holds from the next prompt on.
        store
            .set_prompt_pass(PromptPassKind::ReadOnlyCommands, false, 50)
            .unwrap();
        assert!(!passes("Bash", 51));
        assert_eq!(passed_lately(&store, 52), [(false, 2)]);
    }

    /// ADR 0276, amended 2026-12-17: the artifact switch a Hive turned on
    /// before it went lets no artifact prompt pass, and is no switch now.
    #[test]
    fn a_stored_artifact_switch_lets_nothing_pass() {
        let (store, worker) = store_with_worker();
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO prompt_pass_settings (kind, enabled, updated_at)
                 VALUES ('artifact_reads', 1, 5)",
                [],
            )
            .unwrap();
        for tool in ["Artifact (read)", "Artifact (list)"] {
            assert!(
                !store
                    .prompt_passes_unasked(PromptAnswerId::new(), worker, tool, 10)
                    .unwrap(),
                "{tool}"
            );
        }
        let kinds: Vec<PromptPassKind> = store
            .prompt_passes(10)
            .unwrap()
            .iter()
            .map(|pass| pass.kind)
            .collect();
        assert_eq!(kinds, [PromptPassKind::ReadOnlyCommands]);
    }

    #[test]
    fn one_prompt_asked_twice_counts_once_and_old_ones_go() {
        let (store, worker) = store_with_worker();
        store
            .set_prompt_pass(PromptPassKind::ReadOnlyCommands, true, 1)
            .unwrap();
        let id = PromptAnswerId::new();
        for _ in 0..2 {
            assert!(
                store
                    .prompt_passes_unasked(id, worker, "Bash", 100)
                    .unwrap()
            );
        }
        assert_eq!(passed_lately(&store, 100)[0], (true, 1));
        assert_eq!(
            passed_lately(&store, 100 + super::COUNTED_SECONDS + 1)[0],
            (true, 0)
        );

        let later = 101 + super::KEPT_SECONDS;
        store
            .prompt_passes_unasked(PromptAnswerId::new(), worker, "Bash", later)
            .unwrap();
        let kept: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM passed_prompts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, 1);
    }
}
