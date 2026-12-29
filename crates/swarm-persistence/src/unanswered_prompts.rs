//! The prompts Swarm answered no, because nobody had in time (ADR 0275).
//!
//! The worker's own helper waits and answers; this is what it reports just
//! before. Each is written on the task the worker stopped in, so whoever
//! reviews the work can see what it went on without, and counted for the
//! operator's daily notice.

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::{ControlRoomEventKind, PromptAnswerId, TaskId, WorkerId, prompt_is_answered_no};

use crate::{TaskStore, TaskStoreError, insert_control_room_event, parse_domain_id};

/// The longest tool name kept, as the engine cuts it.
const MAX_TOOL_CHARS: usize = 64;
/// How long a record is kept, as a closed prompt is (ADR 0218).
const KEPT_SECONDS: i64 = 30 * 24 * 60 * 60;
/// The most records kept, whatever their age.
const KEPT_ROWS: i64 = 2_000;

pub(crate) fn migrate_unanswered_prompts(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS unanswered_prompts (
             sequence INTEGER PRIMARY KEY AUTOINCREMENT,
             id TEXT NOT NULL UNIQUE,
             worker_id TEXT NOT NULL REFERENCES worker_profiles(id) ON DELETE CASCADE,
             task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL,
             tool TEXT NOT NULL,
             asked_at INTEGER NOT NULL,
             answered_at INTEGER NOT NULL CHECK (answered_at >= asked_at)
         );
         CREATE INDEX IF NOT EXISTS unanswered_prompts_answered
             ON unanswered_prompts(answered_at);",
    )?;
    crate::add_column_once(
        transaction,
        "permission_prompts",
        "no_at",
        "INTEGER",
        version,
    )
}

/// A prompt a worker's helper waited out, as it reports it.
#[derive(Clone, Copy, Debug)]
pub struct UnansweredPrompt<'a> {
    /// The same for each try at reporting one prompt.
    pub id: PromptAnswerId,
    pub worker_id: WorkerId,
    /// What the prompt asked about, as Swarm names it: `Artifact (read)`.
    pub tool: &'a str,
    pub asked_at: i64,
}

impl TaskStore {
    /// Records that Swarm answers this prompt no, and returns the task it is
    /// written on: the worker's Active one, or none while it has none.
    /// Reporting the same prompt again changes nothing.
    ///
    /// # Errors
    /// `InvalidUnansweredPrompt` for a question, which Swarm never answers, or
    /// a tool no engine would name; otherwise a database failure.
    pub fn record_unanswered_prompt(
        &self,
        prompt: &UnansweredPrompt<'_>,
        now: i64,
    ) -> Result<Option<TaskId>, TaskStoreError> {
        if !prompt_is_answered_no(prompt.tool)
            || prompt.tool.chars().count() > MAX_TOOL_CHARS
            || prompt.tool.chars().any(char::is_control)
        {
            return Err(TaskStoreError::InvalidUnansweredPrompt);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let recorded: Option<Option<String>> = transaction
            .query_row(
                "SELECT task_id FROM unanswered_prompts WHERE id = ?1",
                [prompt.id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(task) = recorded {
            return Ok(task.as_deref().map(parse_domain_id).transpose()?);
        }
        let task: Option<String> = transaction
            .query_row(
                "SELECT id FROM tasks
                 WHERE assigned_worker_id = ?1 AND state = 'active' AND removed_at IS NULL
                 ORDER BY position, id LIMIT 1",
                [prompt.worker_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        transaction.execute(
            "INSERT INTO unanswered_prompts (id, worker_id, task_id, tool, asked_at, answered_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                prompt.id.to_string(),
                prompt.worker_id.to_string(),
                task,
                prompt.tool,
                prompt.asked_at.min(now),
                now
            ],
        )?;
        if let Some(task) = &task {
            transaction.execute(
                "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id, occurred_at)
                 VALUES (?1, 'noted', ?2, 'system', NULL, ?3)",
                params![
                    task,
                    format!(
                        "Nobody answered a permission prompt for {} in 30 minutes, so Swarm \
                         answered no. The worker goes on without it and says here what it could \
                         not read or run.",
                        prompt.tool
                    ),
                    now
                ],
            )?;
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.execute(
            "DELETE FROM unanswered_prompts
             WHERE answered_at < ?1
                OR sequence <= (SELECT sequence FROM unanswered_prompts
                                ORDER BY sequence DESC LIMIT 1 OFFSET ?2)",
            params![now - KEPT_SECONDS, KEPT_ROWS],
        )?;
        transaction.commit()?;
        Ok(task.as_deref().map(parse_domain_id).transpose()?)
    }
}

/// The prompts answered no between two mornings, one line for each worker,
/// tool and task, oldest first, and how many prompts they are.
pub(crate) fn summary_lines(
    transaction: &Transaction<'_>,
    from: i64,
    to: i64,
) -> Result<(i64, Vec<String>), TaskStoreError> {
    let rows = transaction
        .prepare(
            "SELECT worker.name, prompt.tool, COALESCE(task.title, ''), COUNT(*)
             FROM unanswered_prompts prompt
             JOIN worker_profiles worker ON worker.id = prompt.worker_id
             LEFT JOIN tasks task ON task.id = prompt.task_id
             WHERE prompt.answered_at >= ?1 AND prompt.answered_at < ?2
             GROUP BY prompt.worker_id, prompt.tool, prompt.task_id
             ORDER BY MIN(prompt.sequence)",
        )?
        .query_map([from, to], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let total = rows.iter().map(|(_, _, _, times)| times).sum();
    let lines = rows
        .into_iter()
        .map(|(worker, tool, task, times)| {
            let times = match times {
                1 => String::new(),
                times => format!(", {times} times"),
            };
            if task.is_empty() {
                format!("- {worker}: {tool}{times}.")
            } else {
                let task = crate::release_cards::excerpt(&task, crate::daily_notices::LINE_TITLE);
                format!("- {worker}: {tool}{times}, on \"{task}\".")
            }
        })
        .collect();
    Ok((total, lines))
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        PromptAnswerId, ProviderKind, TaskId, TaskState, WorkerId, WorkerSessionId,
    };

    use super::UnansweredPrompt;
    use crate::{TaskStore, TaskStoreError};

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
        store
            .bind_worker_session(worker, WorkerSessionId::new())
            .unwrap();
        (store, worker)
    }

    fn working(store: &TaskStore, worker: WorkerId, title: &str) -> TaskId {
        let task = store.create_task(title, "/workspace/wren").unwrap().id;
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task, worker).unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        task
    }

    fn unanswered(worker_id: WorkerId, tool: &str) -> UnansweredPrompt<'_> {
        UnansweredPrompt {
            id: PromptAnswerId::new(),
            worker_id,
            tool,
            asked_at: 1_000,
        }
    }

    /// What Swarm noted on this task, oldest first.
    fn notes(store: &TaskStore, task: TaskId) -> Vec<String> {
        let connection = store.connection().unwrap();
        let mut statement = connection
            .prepare(
                "SELECT note FROM task_activity
                 WHERE task_id = ?1 AND kind = 'noted' AND actor_kind = 'system'
                 ORDER BY sequence",
            )
            .unwrap();
        statement
            .query_map([task.to_string()], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn kept(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM unanswered_prompts", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[test]
    fn the_no_is_written_once_on_the_task_the_worker_stopped_in() {
        let (store, worker) = store_with_worker();
        let task = working(&store, worker, "Fix the sale page");
        let prompt = unanswered(worker, "Artifact (read)");
        assert_eq!(
            store.record_unanswered_prompt(&prompt, 2_800).unwrap(),
            Some(task)
        );
        assert_eq!(
            notes(&store, task),
            vec![
                "Nobody answered a permission prompt for Artifact (read) in 30 minutes, so Swarm \
                 answered no. The worker goes on without it and says here what it could not read \
                 or run."
            ]
        );

        // Its answer was lost, so the helper says it again.
        assert_eq!(
            store.record_unanswered_prompt(&prompt, 2_805).unwrap(),
            Some(task),
            "the worker still reads which task it is on"
        );
        assert_eq!((notes(&store, task).len(), kept(&store)), (1, 1));

        // The same tool asking again is another prompt.
        store
            .record_unanswered_prompt(&unanswered(worker, "Artifact (read)"), 4_700)
            .unwrap();
        assert_eq!((notes(&store, task).len(), kept(&store)), (2, 2));
    }

    /// Queen has no Active task, and a worker may read between two.
    #[test]
    fn with_no_active_task_it_is_kept_for_the_daily_notice_alone() {
        let (store, worker) = store_with_worker();
        let done = working(&store, worker, "Fix the sale page");
        store.transition_task(done, TaskState::Review).unwrap();
        assert_eq!(
            store
                .record_unanswered_prompt(&unanswered(worker, "Bash"), 2_800)
                .unwrap(),
            None
        );
        assert!(notes(&store, done).is_empty());
        assert_eq!(kept(&store), 1);
    }

    #[test]
    fn a_question_or_a_name_no_engine_sends_is_refused_and_nothing_is_kept() {
        let (store, worker) = store_with_worker();
        let long = "x".repeat(65);
        for tool in ["AskUserQuestion", "ExitPlanMode", "", "Bash\nrm", &long] {
            assert!(
                matches!(
                    store.record_unanswered_prompt(&unanswered(worker, tool), 2_800),
                    Err(TaskStoreError::InvalidUnansweredPrompt)
                ),
                "{tool}"
            );
        }
        assert_eq!(kept(&store), 0);
    }

    #[test]
    fn records_are_kept_thirty_days_and_at_most_two_thousand() {
        let (store, worker) = store_with_worker();
        let day = 24 * 60 * 60;
        let record = |now| {
            store
                .record_unanswered_prompt(&unanswered(worker, "Bash"), now)
                .unwrap();
        };
        record(2_800);
        record(32 * day);
        assert_eq!(kept(&store), 1, "the first is 32 days old");
        for second in 1..=2_050 {
            record(32 * day + second);
        }
        assert_eq!(kept(&store), 2_000);
    }
}
