//! Workers stopped at a permission prompt, as Needs you items (ADR 0206).
//!
//! The engine reports the wait and the tool's name; the API's look at each
//! live session writes what it saw here. One row per worker, so the table is
//! bounded by the roster. A row goes when that worker is seen not waiting, or
//! has no live session; a worker whose session could not be read keeps its
//! row, so a failed read never turns one prompt into two pushes.
//!
//! A row that goes is kept in `permission_prompt_history`, closed at the look
//! that saw it gone (ADR 0218), so prompts can be counted afterwards without
//! someone watching while one is open. That history is bounded by age and by
//! count.

use std::collections::HashMap;

use rusqlite::{OptionalExtension as _, params};
use serde::Serialize;
use swarm_domain::{TaskId, WorkerId};

use crate::{TaskStore, TaskStoreError, parse_domain_id};

/// One worker waiting at a permission prompt.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PermissionPrompt {
    /// The tool the dialog asks about, by name. `None` when the engine reported
    /// the wait without one: an engine that predates the hook, or a dialog
    /// whose hook did not arrive.
    pub tool: Option<String>,
    /// When Swarm first saw this wait.
    pub since: i64,
    /// When Swarm answers it no, if nobody has by then (ADR 0275). `None` when
    /// it waits for a person however long that takes: a worker that started
    /// before the engine could answer.
    #[serde(
        rename = "swarm_answers_no_at",
        skip_serializing_if = "Option::is_none"
    )]
    pub no_at: Option<i64>,
}

/// A worker one look found waiting at a permission prompt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SeenPrompt {
    pub worker_id: WorkerId,
    pub tool: Option<String>,
    /// When Swarm answers it no, if nobody has by then (ADR 0275).
    pub no_at: Option<i64>,
}

/// A worker stopped at a prompt, and what stands behind it (ADR 0272).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StoppedWorker {
    pub worker_id: String,
    pub worker_name: String,
    /// The tool the prompt asks about, when the engine named one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// When Swarm first saw this wait.
    pub since: i64,
    /// When Swarm answers it no, if nobody has by then (ADR 0275).
    #[serde(
        rename = "swarm_answers_no_at",
        skip_serializing_if = "Option::is_none"
    )]
    pub no_at: Option<i64>,
    /// The Active task it stopped in the middle of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_title: Option<String>,
    /// Ready tasks nobody else could take meanwhile.
    pub ready_behind_it: i64,
}

impl StoppedWorker {
    /// What the prompt asks about, in words.
    #[must_use]
    pub fn asks(&self) -> &str {
        self.tool
            .as_deref()
            .unwrap_or("a tool Swarm could not name")
    }
}

/// Whether the worker with this id stands at a prompt now. The operator answers
/// one, or Swarm says no in time (ADR 0275), and never Queen, so its stopped work is not Queen's to recover (ADR 0272).
macro_rules! stands_at_a_prompt {
    ($worker:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM permission_prompts stopped WHERE stopped.worker_id = ",
            $worker,
            ")"
        )
    };
}
pub(crate) use stands_at_a_prompt;

/// Whether the task aliased `$task` can be moved by nobody but the stopped
/// worker aliased `worker`: it is that worker's, or it is shared and no other
/// live worker of the repository is free of a prompt.
macro_rules! waits_behind {
    ($task:literal) => {
        concat!(
            "(",
            $task,
            ".assigned_worker_id = worker.id
              OR (",
            $task,
            ".state = 'ready' AND ",
            $task,
            ".assigned_worker_id IS NULL AND ",
            $task,
            ".shared_repository = worker.repository AND ",
            crate::shared_tasks::sharer!("worker"),
            " AND NOT EXISTS (
                     SELECT 1 FROM worker_profiles other
                     JOIN worker_sessions live
                       ON live.worker_id = other.id AND live.ended_at IS NULL
                     WHERE other.repository = worker.repository AND other.id <> worker.id
                       AND ",
            crate::shared_tasks::sharer!("other"),
            " AND NOT EXISTS (SELECT 1 FROM permission_prompts theirs
                                         WHERE theirs.worker_id = other.id))))"
        )
    };
}

/// How long a closed prompt is kept (ADR 0218).
const HISTORY_SECONDS: i64 = 30 * 24 * 60 * 60;
/// The most closed prompts kept, whatever their age (ADR 0218).
const HISTORY_ROWS: i64 = 2_000;

/// The closed prompts, kept for counting (ADR 0218).
pub(crate) fn migrate_permission_prompt_history(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS permission_prompt_history (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             worker_id TEXT NOT NULL REFERENCES worker_profiles(id) ON DELETE CASCADE,
             tool TEXT,
             opened_at INTEGER NOT NULL,
             closed_at INTEGER NOT NULL CHECK (closed_at >= opened_at)
         );
         CREATE INDEX IF NOT EXISTS permission_prompt_history_closed
             ON permission_prompt_history(closed_at);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

pub(crate) fn migrate_permission_prompts(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS permission_prompts (
             worker_id TEXT PRIMARY KEY REFERENCES worker_profiles(id) ON DELETE CASCADE,
             tool TEXT,
             opened_at INTEGER NOT NULL
         );",
    )?;
    // The push table refuses any kind it does not name.
    if !crate::jira::table_sql_mentions(
        transaction,
        "notification_deliveries",
        "'permission_prompt'",
    )? {
        transaction.execute_batch(
            "CREATE TABLE notification_deliveries_widened (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 operator_id TEXT NOT NULL REFERENCES operators(id) ON DELETE CASCADE,
                 subscription_id TEXT NOT NULL
                     REFERENCES notification_subscriptions(device_id) ON DELETE CASCADE,
                 decision_id TEXT REFERENCES decision_requests(id) ON DELETE CASCADE,
                 subject_key TEXT NOT NULL,
                 urgency TEXT NOT NULL CHECK (urgency IN ('normal','time_sensitive')),
                 kind TEXT NOT NULL CHECK (kind IN (
                     'decision','assist','queen_automation','held_delivery',
                     'email_reply','jira_resolution','github_review','permission_prompt',
                     'test'
                 )),
                 state TEXT NOT NULL CHECK (state IN ('queued','dispatching')),
                 attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 5),
                 available_at INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 CHECK ((kind = 'decision' AND decision_id IS NOT NULL)
                        OR (kind <> 'decision' AND decision_id IS NULL)),
                 UNIQUE(subject_key, subscription_id)
             );
             INSERT INTO notification_deliveries_widened (
                 id, operator_id, subscription_id, decision_id, subject_key,
                 urgency, kind, state, attempts, available_at, created_at
             )
             SELECT id, operator_id, subscription_id, decision_id, subject_key,
                    urgency, kind, state, attempts, available_at, created_at
             FROM notification_deliveries;
             DROP TABLE notification_deliveries;
             ALTER TABLE notification_deliveries_widened RENAME TO notification_deliveries;",
        )?;
    }
    transaction.pragma_update(None, "user_version", version)
}

impl TaskStore {
    /// Records what one look at the live sessions saw.
    ///
    /// `waiting` are the workers seen at a permission prompt.
    /// `cleared` are the workers seen not waiting, or with no live session.
    /// Anyone in neither keeps their row. A wait already recorded keeps when
    /// it was first seen unless its tool, or when Swarm answers it, changed:
    /// that is a new dialog.
    ///
    /// # Errors
    /// Returns database failures.
    pub fn sync_permission_prompts(
        &self,
        waiting: &[SeenPrompt],
        cleared: &[WorkerId],
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        for worker in cleared {
            close_prompt(&transaction, *worker, now)?;
        }
        for seen in waiting {
            let worker = seen.worker_id.to_string();
            let recorded: Option<(Option<String>, Option<i64>)> = transaction
                .query_row(
                    "SELECT tool, no_at FROM permission_prompts WHERE worker_id = ?1",
                    [&worker],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if recorded.is_some_and(|(tool, no_at)| tool == seen.tool && no_at == seen.no_at) {
                continue;
            }
            // Another dialog, so the one before it closed.
            close_prompt(&transaction, seen.worker_id, now)?;
            // A worker deleted since the look has no row to keep.
            transaction.execute(
                "INSERT INTO permission_prompts (worker_id, tool, opened_at, no_at)
                 SELECT id, ?2, ?3, ?4 FROM worker_profiles WHERE id = ?1",
                params![worker, seen.tool, now, seen.no_at],
            )?;
        }
        transaction.execute(
            "DELETE FROM permission_prompt_history
             WHERE closed_at < ?1
                OR id <= (SELECT id FROM permission_prompt_history
                          ORDER BY id DESC LIMIT 1 OFFSET ?2)",
            params![now - HISTORY_SECONDS, HISTORY_ROWS],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Every worker waiting at a permission prompt, as the roster shows it and
    /// as Needs you counts it.
    ///
    /// # Errors
    /// Returns database or stored-identity failures.
    pub fn permission_prompts(
        &self,
    ) -> Result<HashMap<WorkerId, PermissionPrompt>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT prompt.worker_id, prompt.tool, prompt.opened_at, prompt.no_at
                 FROM permission_prompts prompt
                 JOIN worker_profiles worker
                   ON worker.id = prompt.worker_id AND worker.archived_at IS NULL",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                parse_domain_id::<WorkerId>(&row.get::<_, String>(0)?)?,
                PermissionPrompt {
                    tool: row.get(1)?,
                    since: row.get(2)?,
                    no_at: row.get(3)?,
                },
            ))
        })?;
        Ok(rows.collect::<Result<HashMap<_, _>, _>>()?)
    }

    /// Every worker stopped at a prompt, longest first, with what stands
    /// behind it (ADR 0272).
    ///
    /// # Errors
    /// Returns database failures.
    pub fn stopped_workers(&self) -> Result<Vec<StoppedWorker>, TaskStoreError> {
        self.stopped_workers_behind(None)
    }

    /// The stopped workers this task waits for: its own worker, or every live
    /// worker that could take it when it is shared. Empty when somebody else
    /// could still move it.
    ///
    /// # Errors
    /// Returns database failures.
    pub fn stopped_workers_holding(
        &self,
        task_id: TaskId,
    ) -> Result<Vec<StoppedWorker>, TaskStoreError> {
        self.stopped_workers_behind(Some(task_id))
    }

    fn stopped_workers_behind(
        &self,
        task_id: Option<TaskId>,
    ) -> Result<Vec<StoppedWorker>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(concat!(
            "SELECT worker.id, worker.name, prompt.tool, prompt.opened_at, prompt.no_at,
                    active.id, active.title,
                    (SELECT COUNT(*) FROM tasks waiting
                      WHERE waiting.state = 'ready' AND waiting.removed_at IS NULL AND ",
            waits_behind!("waiting"),
            ")
             FROM permission_prompts prompt
             JOIN worker_profiles worker
               ON worker.id = prompt.worker_id AND worker.archived_at IS NULL
             LEFT JOIN tasks active ON active.id = (
                 SELECT held.id FROM tasks held
                 WHERE held.assigned_worker_id = worker.id
                   AND held.state = 'active' AND held.removed_at IS NULL
                 ORDER BY held.position, held.id LIMIT 1)
             WHERE ?1 IS NULL
                OR EXISTS (SELECT 1 FROM tasks asked
                            WHERE asked.id = ?1 AND asked.removed_at IS NULL AND ",
            waits_behind!("asked"),
            ")
             ORDER BY prompt.opened_at, worker.id"
        ))?;
        let rows = statement.query_map([task_id.map(|id| id.to_string())], |row| {
            Ok(StoppedWorker {
                worker_id: row.get(0)?,
                worker_name: row.get(1)?,
                tool: row.get(2)?,
                since: row.get(3)?,
                no_at: row.get(4)?,
                task_id: row.get(5)?,
                task_title: row.get(6)?,
                ready_behind_it: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

/// Moves a worker's open prompt, if it has one, into the history, closed at
/// `now`: the look that saw it gone (ADR 0218).
fn close_prompt(
    transaction: &rusqlite::Transaction<'_>,
    worker: WorkerId,
    now: i64,
) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT INTO permission_prompt_history (worker_id, tool, opened_at, closed_at)
         SELECT worker_id, tool, opened_at, MAX(opened_at, ?2)
         FROM permission_prompts WHERE worker_id = ?1",
        params![worker.to_string(), now],
    )?;
    transaction.execute(
        "DELETE FROM permission_prompts WHERE worker_id = ?1",
        [worker.to_string()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        NotificationPolicy, PresenceDeviceClass, PresenceDeviceId, PresenceMode, ProviderKind,
    };

    use super::{PermissionPrompt, SeenPrompt};
    use crate::{PushSubscriptionInput, TaskStore};

    fn store_with_worker() -> (TaskStore, swarm_domain::WorkerId) {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Wren",
                ProviderKind::ClaudeCode,
                "/workspace/wren",
                false,
                1,
            )
            .unwrap();
        (store, worker.id)
    }

    fn seen(worker_id: swarm_domain::WorkerId, tool: Option<String>) -> SeenPrompt {
        SeenPrompt {
            worker_id,
            tool,
            no_at: None,
        }
    }

    fn needs_you(store: &TaskStore) -> Vec<(&'static str, String, i64)> {
        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        crate::attention::needs_you_subjects(&transaction, 2_000)
            .unwrap()
            .into_iter()
            .filter(|subject| subject.kind == "permission_prompt")
            .map(|subject| (subject.kind, subject.subject_key, subject.created_at))
            .collect()
    }

    #[test]
    fn a_worker_at_a_permission_prompt_is_one_needs_you_item_until_it_is_seen_answered() {
        let (store, worker) = store_with_worker();
        let tool = Some("Artifact".to_owned());
        store
            .sync_permission_prompts(&[seen(worker, tool.clone())], &[], 100)
            .unwrap();
        store
            .sync_permission_prompts(&[seen(worker, tool.clone())], &[], 130)
            .unwrap();
        assert_eq!(
            store.permission_prompts().unwrap()[&worker],
            PermissionPrompt {
                tool,
                since: 100,
                no_at: None
            },
            "the same wait keeps when it was first seen"
        );
        assert_eq!(
            needs_you(&store),
            vec![("permission_prompt", format!("permission:{worker}:100"), 100)]
        );

        // A look that could not read the worker says nothing about it.
        store.sync_permission_prompts(&[], &[], 160).unwrap();
        assert_eq!(needs_you(&store).len(), 1);

        store.sync_permission_prompts(&[], &[worker], 190).unwrap();
        assert!(store.permission_prompts().unwrap().is_empty());
        assert!(needs_you(&store).is_empty());
    }

    #[test]
    fn another_tool_is_a_new_dialog_and_a_new_item() {
        let (store, worker) = store_with_worker();
        store
            .sync_permission_prompts(&[seen(worker, Some("Artifact".to_owned()))], &[], 100)
            .unwrap();
        store
            .sync_permission_prompts(&[seen(worker, Some("Bash".to_owned()))], &[], 130)
            .unwrap();
        assert_eq!(
            needs_you(&store),
            vec![("permission_prompt", format!("permission:{worker}:130"), 130)]
        );
    }

    /// ADR 0275: when Swarm answers the prompt no goes with it wherever it is
    /// read, and the same tool asking again is another dialog.
    #[test]
    fn a_prompt_says_when_swarm_answers_it_and_a_later_one_is_its_own() {
        let (store, worker) = store_with_worker();
        let asked = |no_at| SeenPrompt {
            no_at: Some(no_at),
            ..seen(worker, Some("Artifact (read)".to_owned()))
        };
        store
            .sync_permission_prompts(&[asked(1_890)], &[], 100)
            .unwrap();
        store
            .sync_permission_prompts(&[asked(1_890)], &[], 130)
            .unwrap();
        let prompt = &store.permission_prompts().unwrap()[&worker];
        assert_eq!((prompt.since, prompt.no_at), (100, Some(1_890)));
        assert_eq!(store.stopped_workers().unwrap()[0].no_at, Some(1_890));
        assert_eq!(
            serde_json::to_value(prompt).unwrap(),
            serde_json::json!({
                "tool": "Artifact (read)", "since": 100, "swarm_answers_no_at": 1_890
            })
        );

        store
            .sync_permission_prompts(&[asked(3_700)], &[], 1_920)
            .unwrap();
        let prompt = &store.permission_prompts().unwrap()[&worker];
        assert_eq!((prompt.since, prompt.no_at), (1_920, Some(3_700)));
        assert_eq!(
            history(&store),
            vec![(Some("Artifact (read)".to_owned()), 100, 1_920)]
        );
        assert_eq!(
            needs_you(&store),
            vec![(
                "permission_prompt",
                format!("permission:{worker}:1920"),
                1_920
            )]
        );
    }

    /// What the history kept: tool, opened, closed.
    fn history(store: &TaskStore) -> Vec<(Option<String>, i64, i64)> {
        let connection = store.connection().unwrap();
        let mut statement = connection
            .prepare("SELECT tool, opened_at, closed_at FROM permission_prompt_history ORDER BY id")
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn a_prompt_seen_answered_is_kept_with_when_it_opened_and_closed() {
        let (store, worker) = store_with_worker();
        let tool = Some("Artifact".to_owned());
        store
            .sync_permission_prompts(&[seen(worker, tool.clone())], &[], 100)
            .unwrap();
        store
            .sync_permission_prompts(&[seen(worker, tool.clone())], &[], 130)
            .unwrap();
        assert!(
            history(&store).is_empty(),
            "an open prompt is not history yet"
        );

        // A look that could not read the worker closes nothing.
        store.sync_permission_prompts(&[], &[], 145).unwrap();
        assert!(history(&store).is_empty());

        store.sync_permission_prompts(&[], &[worker], 160).unwrap();
        assert_eq!(history(&store), vec![(tool.clone(), 100, 160)]);

        // Seen not waiting again: nothing open, nothing more kept.
        store.sync_permission_prompts(&[], &[worker], 190).unwrap();
        assert_eq!(history(&store), vec![(tool, 100, 160)]);
    }

    #[test]
    fn another_tool_closes_the_prompt_before_it() {
        let (store, worker) = store_with_worker();
        store
            .sync_permission_prompts(&[seen(worker, Some("Artifact".to_owned()))], &[], 100)
            .unwrap();
        store
            .sync_permission_prompts(&[seen(worker, Some("Bash".to_owned()))], &[], 130)
            .unwrap();
        store
            .sync_permission_prompts(&[seen(worker, None)], &[], 160)
            .unwrap();
        assert_eq!(
            history(&store),
            vec![
                (Some("Artifact".to_owned()), 100, 130),
                (Some("Bash".to_owned()), 130, 160),
            ]
        );
        assert_eq!(store.permission_prompts().unwrap()[&worker].since, 160);
    }

    #[test]
    fn the_history_keeps_thirty_days_and_at_most_two_thousand_prompts() {
        let (store, worker) = store_with_worker();
        let day = 24 * 60 * 60;
        let tool = Some("Artifact".to_owned());
        store
            .sync_permission_prompts(&[seen(worker, tool.clone())], &[], 0)
            .unwrap();
        store.sync_permission_prompts(&[], &[worker], 10).unwrap();
        store
            .sync_permission_prompts(&[seen(worker, tool.clone())], &[], 20 * day)
            .unwrap();
        store
            .sync_permission_prompts(&[], &[worker], 20 * day + 10)
            .unwrap();
        assert_eq!(history(&store).len(), 2);

        // A look 31 days on drops the first, closed 31 days before it.
        store.sync_permission_prompts(&[], &[], 31 * day).unwrap();
        assert_eq!(history(&store), vec![(tool, 20 * day, 20 * day + 10)]);

        for second in 0..2_100 {
            let now = 31 * day + 2 * second;
            store
                .sync_permission_prompts(&[seen(worker, Some("Bash".to_owned()))], &[], now)
                .unwrap();
            store
                .sync_permission_prompts(&[], &[worker], now + 1)
                .unwrap();
        }
        let kept = history(&store);
        assert_eq!(kept.len(), 2_000, "bounded by count, not only by age");
        assert_eq!(
            kept.last().unwrap().2,
            31 * day + 2 * 2_099 + 1,
            "the newest prompts are the ones kept"
        );
    }

    #[test]
    fn a_wait_reported_without_a_tool_is_still_an_item() {
        let (store, worker) = store_with_worker();
        store
            .sync_permission_prompts(&[seen(worker, None)], &[], 100)
            .unwrap();
        assert_eq!(store.permission_prompts().unwrap()[&worker].tool, None);
        assert_eq!(needs_you(&store).len(), 1);
    }

    #[test]
    fn an_archived_worker_is_neither_listed_nor_counted() {
        let (store, worker) = store_with_worker();
        store
            .sync_permission_prompts(&[seen(worker, Some("Artifact".to_owned()))], &[], 100)
            .unwrap();
        store.archive_worker_profile(worker).unwrap();
        assert!(store.permission_prompts().unwrap().is_empty());
        assert!(
            needs_you(&store).is_empty(),
            "the roster leaves it out, so Needs you does"
        );
    }

    /// The push table refused any kind it did not name.
    #[test]
    fn a_permission_prompt_can_be_pushed() {
        let (store, worker) = store_with_worker();
        store
            .save_notification_subscription(
                &PushSubscriptionInput {
                    device_id: PresenceDeviceId::new(),
                    device_class: PresenceDeviceClass::Mobile,
                    endpoint: "https://fcm.googleapis.com/fcm/send/prompt".to_owned(),
                    p256dh: vec![7; 65],
                    auth: vec![9; 16],
                },
                10,
            )
            .unwrap();
        store
            .set_notification_policy(NotificationPolicy::AllDecisions, 11)
            .unwrap();
        store
            .set_manual_presence(Some(PresenceMode::Reachable), 12)
            .unwrap();
        store
            .sync_permission_prompts(&[seen(worker, Some("Artifact".to_owned()))], &[], 1_400)
            .unwrap();

        store.sweep_attention_notifications(1_500).unwrap();
        let queued = store.claim_notification_deliveries(1_600).unwrap();

        assert_eq!(queued.len(), 1, "the waiting worker must notify");
        assert!(queued[0].decision_id.is_none());
    }
}
