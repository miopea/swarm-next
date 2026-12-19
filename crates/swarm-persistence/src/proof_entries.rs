//! A task's proof entry, kept from its handoff until its folder's hook files
//! it on the operator's outside board (ADR 0322).
//!
//! The hook of ADR 0317 runs when a task's work ships. It is given the task's
//! entry, files it, and says which entry now names the task. Work that built
//! nothing has no deployment to wait for, so its hook runs before the task
//! closes, and the task closes once the entry is confirmed.
//!
//! WHAT THIS WILL NOT DO: file an entry for code nobody recorded in
//! production. People would check a page the change is not on. The task says
//! so, and the entry goes up when its production deployment is recorded.

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use swarm_domain::{ProofAnswer, ProofEntry, TaskId, TaskState};
use uuid::Uuid;

use crate::task_checks::note_on;
use crate::{TaskStore, TaskStoreError};

/// Adds the entry each task's handoff carries, and lets a hook run have no
/// deployment behind it.
pub(crate) fn migrate_proof_entries(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_proof_entries (
             task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
             -- What a person checks, as JSON, or why there is nothing to check.
             entry TEXT,
             nothing_because TEXT,
             written_at INTEGER NOT NULL,
             -- The entry on the outside board that names this task.
             placed_as TEXT,
             CHECK ((entry IS NULL) != (nothing_because IS NULL)),
             CHECK (placed_as IS NULL OR entry IS NOT NULL)
         );
         CREATE TABLE deployment_hook_runs_by_task (
             id TEXT PRIMARY KEY,
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             -- The deployment that caused it. NULL for work that built nothing,
             -- whose hook files its proof entry before it closes.
             deployment_id TEXT UNIQUE
                 REFERENCES task_deployments(id) ON DELETE CASCADE,
             state TEXT NOT NULL
                 CHECK (state IN ('queued', 'running', 'done', 'failed', 'no_hook')),
             attempts INTEGER NOT NULL DEFAULT 0
                 CHECK (attempts BETWEEN 0 AND 3),
             available_at INTEGER NOT NULL,
             hook TEXT,
             last_error TEXT,
             created_at INTEGER NOT NULL DEFAULT (unixepoch()),
             updated_at INTEGER NOT NULL DEFAULT (unixepoch())
         );
         INSERT INTO deployment_hook_runs_by_task
             (id, task_id, deployment_id, state, attempts, available_at, hook,
              last_error, created_at, updated_at)
         SELECT deployment_id, task_id, deployment_id, state, attempts, available_at,
                hook, last_error, created_at, updated_at
           FROM deployment_hook_runs;
         DROP TABLE deployment_hook_runs;
         ALTER TABLE deployment_hook_runs_by_task RENAME TO deployment_hook_runs;
         CREATE INDEX deployment_hook_runs_due
             ON deployment_hook_runs(state, available_at);
         CREATE INDEX deployment_hook_runs_by_task_id
             ON deployment_hook_runs(task_id);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// What a handoff's note says about a person's look, read before anything is
/// written so an entry written wrongly refuses the whole move.
pub(crate) fn read_handoff(
    target: TaskState,
    note: &str,
) -> Result<Option<ProofAnswer>, TaskStoreError> {
    if !matches!(target, TaskState::Review | TaskState::AwaitingRelease) {
        return Ok(None);
    }
    swarm_domain::parse_proof_entry(note)
        .map_err(|error| TaskStoreError::InvalidProofEntry(error.message()))
}

/// Keeps what the latest handoff says. One already on the board stays there,
/// and a later handoff's words do not move it.
pub(crate) fn record(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    answer: &ProofAnswer,
    now: i64,
) -> Result<(), TaskStoreError> {
    let (entry, nothing) = match answer {
        ProofAnswer::Entry(entry) => (
            Some(serde_json::to_string(entry).map_err(|_| {
                TaskStoreError::IntegrityFailure("a proof entry could not be written".into())
            })?),
            None,
        ),
        ProofAnswer::Nothing { why } => (None, Some(why.as_str())),
    };
    transaction.execute(
        "INSERT INTO task_proof_entries (task_id, entry, nothing_because, written_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(task_id) DO UPDATE SET
             entry = excluded.entry,
             nothing_because = excluded.nothing_because,
             written_at = excluded.written_at
         WHERE placed_as IS NULL",
        params![task_id.to_string(), entry, nothing, now],
    )?;
    Ok(())
}

/// A step left after a release that people check becomes the task's entry. A
/// task whose handoff already carries one keeps it: a second would be lost.
pub(crate) fn record_step(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    entry: &ProofEntry,
    now: i64,
) -> Result<(), TaskStoreError> {
    if let Some(held) = entry_of(transaction, task_id)?
        && held.entry != *entry
    {
        return Err(TaskStoreError::InvalidStepsLeft(format!(
            "This task's handoff already carries a proof entry, \"{}\", and a task has one. Leave \
             this step out if that entry covers it.",
            held.entry.title
        )));
    }
    record(
        transaction,
        task_id,
        &ProofAnswer::Entry(entry.clone()),
        now,
    )
}

/// What a person checks on a task, and where it is filed.
struct Held {
    entry: ProofEntry,
    written_at: i64,
    placed_as: Option<String>,
}

fn entry_of(connection: &Connection, task_id: TaskId) -> Result<Option<Held>, TaskStoreError> {
    connection
        .query_row(
            "SELECT entry, written_at, placed_as FROM task_proof_entries
             WHERE task_id = ?1 AND entry IS NOT NULL",
            [task_id.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?
        .map(|(entry, written_at, placed_as)| {
            Ok(Held {
                entry: serde_json::from_str(&entry).map_err(|_| {
                    TaskStoreError::IntegrityFailure("a proof entry could not be read".into())
                })?,
                written_at,
                placed_as,
            })
        })
        .transpose()
}

/// The task's entry as its hook is given it, as JSON.
pub(crate) fn for_hook(connection: &Connection, task_id: &str) -> rusqlite::Result<Option<String>> {
    connection
        .query_row(
            "SELECT entry FROM task_proof_entries WHERE task_id = ?1",
            [task_id],
            |row| row.get(0),
        )
        .optional()
        .map(Option::flatten)
}

/// The hook said this entry on the board names the task.
pub(crate) fn place(
    transaction: &Transaction<'_>,
    task_id: &str,
    key: &str,
) -> rusqlite::Result<()> {
    transaction.execute(
        "UPDATE task_proof_entries SET placed_as = ?2 WHERE task_id = ?1 AND entry IS NOT NULL",
        params![task_id, key],
    )?;
    Ok(())
}

/// Queues the hook of a task that built nothing, to file its proof entry.
fn queue_look(transaction: &Transaction<'_>, task_id: TaskId, now: i64) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT INTO deployment_hook_runs (id, task_id, state, available_at, created_at)
         VALUES (?1, ?2, 'queued', ?3, ?3)",
        params![Uuid::now_v7().to_string(), task_id.to_string(), now],
    )?;
    Ok(())
}

/// A task closed with its entry not on the board: files it when nothing was
/// built, and otherwise says what it waits for.
pub(crate) fn on_close(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    now: i64,
) -> Result<(), TaskStoreError> {
    if entry_of(transaction, task_id)?.is_none_or(|held| held.placed_as.is_some()) {
        return Ok(());
    }
    let (run, built): (bool, bool) = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM deployment_hook_runs WHERE task_id = ?1),
                EXISTS(SELECT 1 FROM task_commits WHERE task_id = ?1)",
        [task_id.to_string()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if run {
        return Ok(());
    }
    if built {
        return note_on(
            transaction,
            task_id,
            "This closed with no production deployment recorded, so its proof entry is not on the \
             board: people would check a page the change may not be on. Record the production \
             deployment with swarm_record_deployment and Swarm files it (ADR 0322).",
        );
    }
    queue_look(transaction, task_id, now)?;
    Ok(())
}

/// Whether a reviewed task that built nothing may close by itself.
pub(crate) enum LookBeforeClose {
    /// No entry, or no hook took it.
    Close,
    /// Its entry on the board, by its key there.
    Placed(String),
    /// Its hook has yet to file the entry, failed to, or another task waits
    /// on this one.
    Wait,
}

impl TaskStore {
    /// Whether this task's handoffs say what a person checks, or that nobody
    /// has anything to.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn answers_for_a_look(&self, task_id: TaskId) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        Ok(connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_proof_entries WHERE task_id = ?1)",
            [task_id.to_string()],
            |row| row.get(0),
        )?)
    }

    /// Asks a finished task's hook for its proof entry, and answers whether
    /// the task may close now (ADR 0322).
    ///
    /// ⚠️ A TASK ANOTHER ONE WAITS ON STAYS OPEN. Closing it starts that other
    /// task, which may need the answer itself and not the entry that asks for
    /// it. Nothing on the board says which, so Queen does.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub(crate) fn look_before_close(
        &self,
        task_id: TaskId,
        now: i64,
    ) -> Result<LookBeforeClose, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let Some(held) = entry_of(&transaction, task_id)? else {
            return Ok(LookBeforeClose::Close);
        };
        let Some(key) = held.placed_as else {
            let last: Option<(String, i64)> = transaction
                .query_row(
                    "SELECT state, created_at FROM deployment_hook_runs WHERE task_id = ?1
                     ORDER BY created_at DESC, id DESC LIMIT 1",
                    [task_id.to_string()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            // One asked for before the entry was rewritten says nothing of it.
            let state = last.and_then(|(state, at)| {
                (state == "queued" || state == "running" || at >= held.written_at).then_some(state)
            });
            return match state.as_deref() {
                None => {
                    queue_look(&transaction, task_id, now)?;
                    transaction.commit()?;
                    Ok(LookBeforeClose::Wait)
                }
                Some("no_hook") => Ok(LookBeforeClose::Close),
                // On its way, or failed: its history says why, and Queen has
                // it in Review.
                Some(_) => Ok(LookBeforeClose::Wait),
            };
        };
        let waiting: Option<String> = transaction
            .query_row(
                "SELECT dependent.id FROM task_prerequisites link
                   JOIN tasks dependent ON dependent.id = link.task_id
                  WHERE link.prerequisite_id = ?1 AND dependent.removed_at IS NULL
                    AND dependent.state NOT IN ('completed', 'abandoned')
                  ORDER BY dependent.id LIMIT 1",
                [task_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(waiting) = waiting else {
            return Ok(LookBeforeClose::Placed(key));
        };
        let note = format!(
            "Its proof entry {key} is on the board, and task {waiting} waits on this one, so Swarm \
             does not close it (ADR 0322). Queen: complete it if that task can go on before \
             anyone has checked the entry."
        );
        let said: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_activity WHERE task_id = ?1 AND note = ?2)",
            params![task_id.to_string(), note],
            |row| row.get(0),
        )?;
        if !said {
            note_on(&transaction, task_id, &note)?;
            transaction.commit()?;
        }
        Ok(LookBeforeClose::Wait)
    }
}

#[cfg(test)]
#[path = "proof_entries_tests.rs"]
mod tests;
