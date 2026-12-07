//! Workers stopped at a permission prompt, as Needs you items (ADR 0206).
//!
//! The engine reports the wait and the tool's name; the API's look at each
//! live session writes what it saw here. One row per worker, so the table is
//! bounded by the roster. A row goes when that worker is seen not waiting, or
//! has no live session; a worker whose session could not be read keeps its
//! row, so a failed read never turns one prompt into two pushes.

use std::collections::HashMap;

use rusqlite::{OptionalExtension as _, params};
use serde::Serialize;
use swarm_domain::WorkerId;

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
    /// `waiting` are the workers seen at a permission prompt, with its tool.
    /// `cleared` are the workers seen not waiting, or with no live session.
    /// Anyone in neither keeps their row. A wait already recorded keeps when
    /// it was first seen unless its tool changed, which is a new dialog.
    ///
    /// # Errors
    /// Returns database failures.
    pub fn sync_permission_prompts(
        &self,
        waiting: &[(WorkerId, Option<String>)],
        cleared: &[WorkerId],
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        for worker in cleared {
            transaction.execute(
                "DELETE FROM permission_prompts WHERE worker_id = ?1",
                [worker.to_string()],
            )?;
        }
        for (worker, tool) in waiting {
            let recorded: Option<Option<String>> = transaction
                .query_row(
                    "SELECT tool FROM permission_prompts WHERE worker_id = ?1",
                    [worker.to_string()],
                    |row| row.get(0),
                )
                .optional()?;
            if recorded.as_ref() == Some(tool) {
                continue;
            }
            // A worker deleted since the look has no row to keep.
            transaction.execute(
                "INSERT OR REPLACE INTO permission_prompts (worker_id, tool, opened_at)
                 SELECT id, ?2, ?3 FROM worker_profiles WHERE id = ?1",
                params![worker.to_string(), tool, now],
            )?;
        }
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
            "SELECT prompt.worker_id, prompt.tool, prompt.opened_at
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
                },
            ))
        })?;
        Ok(rows.collect::<Result<HashMap<_, _>, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        NotificationPolicy, PresenceDeviceClass, PresenceDeviceId, PresenceMode, ProviderKind,
    };

    use super::PermissionPrompt;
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
            .sync_permission_prompts(&[(worker, tool.clone())], &[], 100)
            .unwrap();
        store
            .sync_permission_prompts(&[(worker, tool.clone())], &[], 130)
            .unwrap();
        assert_eq!(
            store.permission_prompts().unwrap()[&worker],
            PermissionPrompt { tool, since: 100 },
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
            .sync_permission_prompts(&[(worker, Some("Artifact".to_owned()))], &[], 100)
            .unwrap();
        store
            .sync_permission_prompts(&[(worker, Some("Bash".to_owned()))], &[], 130)
            .unwrap();
        assert_eq!(
            needs_you(&store),
            vec![("permission_prompt", format!("permission:{worker}:130"), 130)]
        );
    }

    #[test]
    fn a_wait_reported_without_a_tool_is_still_an_item() {
        let (store, worker) = store_with_worker();
        store
            .sync_permission_prompts(&[(worker, None)], &[], 100)
            .unwrap();
        assert_eq!(store.permission_prompts().unwrap()[&worker].tool, None);
        assert_eq!(needs_you(&store).len(), 1);
    }

    #[test]
    fn an_archived_worker_is_neither_listed_nor_counted() {
        let (store, worker) = store_with_worker();
        store
            .sync_permission_prompts(&[(worker, Some("Artifact".to_owned()))], &[], 100)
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
            .sync_permission_prompts(&[(worker, Some("Artifact".to_owned()))], &[], 1_400)
            .unwrap();

        store.sweep_attention_notifications(1_500).unwrap();
        let queued = store.claim_notification_deliveries(1_600).unwrap();

        assert_eq!(queued.len(), 1, "the waiting worker must notify");
        assert!(queued[0].decision_id.is_none());
    }
}
