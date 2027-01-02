use std::{
    collections::{HashMap, HashSet},
    str::FromStr,
};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use swarm_domain::{
    ApiaryId, ControlRoomEventKind, JiraIssueLink, JiraProjectBinding, JiraProjectBindingId,
    JiraProjectScope, JiraStatusMapping, Task, TaskActivityActor, TaskActivityActorKind, TaskId,
    TaskPriority, TaskState,
};

use super::{TaskStore, TaskStoreError, insert_control_room_event, parse_domain_id};

const MAX_PROJECT_ID_BYTES: usize = 128;
const MAX_PROJECT_KEY_BYTES: usize = 64;
const MAX_PROJECT_NAME_BYTES: usize = 240;
const MAX_JIRA_STATUSES: usize = 128;
const MAX_STATUS_ID_BYTES: usize = 128;
const MAX_STATUS_NAME_BYTES: usize = 240;
const MAX_ISSUES_PER_SYNC: usize = 100;
const MAX_ISSUE_ID_BYTES: usize = 128;
const MAX_ISSUE_KEY_BYTES: usize = 128;
const MAX_REMOTE_TIMESTAMP_BYTES: usize = 128;
const MAX_TRANSITION_CLAIMS: i64 = 16;
const MAX_TRANSITION_ATTEMPTS: i64 = 3;
const MAX_PENDING_TRANSITIONS: i64 = 256;
const MAX_PENDING_COMMENTS: i64 = 256;
pub(crate) const MAX_COMMENT_BYTES: usize = 4_000;
/// The most held resolutions one read returns. Each is one completed task, so
/// a Hive with more than this waiting has a backlog the card already shows.
const MAX_HELD_RESOLUTIONS_LISTED: i64 = 200;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JiraCommentDispatch {
    pub id: String,
    pub task_id: TaskId,
    pub issue_key: String,
    pub body: String,
    /// A note the person who raised the ticket must not see (ADR 0361).
    pub staff_only: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JiraTransitionDispatch {
    pub id: String,
    pub task_id: TaskId,
    pub issue_key: String,
    pub target_task_state: TaskState,
    pub target_status_ids: Vec<String>,
}

/// A completed task whose Jira resolution waits for the operator (ADR 0120).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HeldJiraResolution {
    pub task_id: TaskId,
    pub issue_key: String,
    pub project_name: String,
    pub title: String,
    /// When the resolution started waiting.
    pub held_since: i64,
    /// When a comment last reached the ticket, or None when none ever has.
    ///
    /// The requester's complaint was a ticket resolved with nothing posted on
    /// it, so the card has to say so before the operator confirms one.
    pub last_reply_at: Option<i64>,
    /// That comment, so the card shows what the requester was told.
    pub last_reply: Option<String>,
    /// The worker's handoff into review, so the operator can see what was done
    /// without opening the task.
    pub handoff: Option<String>,
}

/// Jira's description of a linked issue, edited after the task was taken or
/// closed and kept beside the task's own rather than written over it (ADR 0133).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct JiraDescriptionChange {
    pub issue_key: String,
    pub description: String,
    /// When a sync first read this text from Jira.
    pub seen_at: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JiraTransitionFailure {
    Retryable,
    Conflict,
    Uncertain,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JiraProjectBindingInput<'a> {
    pub project_id: &'a str,
    pub project_key: &'a str,
    pub project_name: &'a str,
    pub scope: JiraProjectScope,
    pub apiary_id: Option<ApiaryId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JiraIssueSnapshot<'a> {
    pub issue_id: &'a str,
    pub issue_key: &'a str,
    pub summary: &'a str,
    pub description: &'a str,
    pub status_id: &'a str,
    pub status_name: &'a str,
    pub assignee_account_id: Option<&'a str>,
    pub assignee_name: Option<&'a str>,
    /// The ticket's reporter: in a service desk, the person who raised it.
    pub reporter_name: Option<&'a str>,
    pub remote_updated_at: &'a str,
    /// Applied on FIRST IMPORT ONLY; see the insert below.
    pub priority: TaskPriority,
}

impl TaskStore {
    /// Creates or refreshes one project binding using Jira's immutable project id.
    /// Existing workflow mappings survive project key or name changes.
    ///
    /// # Errors
    ///
    /// Returns an error when the project is invalid or persistence fails.
    pub fn upsert_jira_project_binding(
        &self,
        input: &JiraProjectBindingInput<'_>,
    ) -> Result<JiraProjectBinding, TaskStoreError> {
        let project_id = input.project_id.trim();
        let project_key = input.project_key.trim();
        let project_name = input.project_name.trim();
        validate_project(
            project_id,
            project_key,
            project_name,
            input.scope,
            input.apiary_id,
        )?;
        let identity = self.local_hive_identity()?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let existing_id = transaction
            .query_row(
                "SELECT id FROM jira_project_bindings WHERE hive_id = ?1 AND project_id = ?2",
                params![identity.hive.id.to_string(), project_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let id = existing_id
            .as_deref()
            .map(parse_domain_id::<JiraProjectBindingId>)
            .transpose()?
            .unwrap_or_default();
        transaction.execute(
            "INSERT INTO jira_project_bindings (
                 id, hive_id, project_id, project_key, project_name, scope, apiary_id,
                 access_verified
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)
             ON CONFLICT(hive_id, project_id) DO UPDATE SET
                 project_key = excluded.project_key,
                 project_name = excluded.project_name,
                 scope = excluded.scope,
                 apiary_id = excluded.apiary_id,
                 default_worker_id = NULL,
                 access_verified = 1,
                 updated_at = unixepoch()",
            params![
                id.to_string(),
                identity.hive.id.to_string(),
                project_id,
                project_key,
                project_name,
                input.scope.to_string(),
                input.apiary_id.map(|value| value.to_string()),
            ],
        )?;
        transaction.commit()?;
        drop(connection);
        self.get_jira_project_binding(id)
    }

    /// Lists the local Hive's Jira project bindings.
    ///
    /// # Errors
    ///
    /// Returns an error when Hive identity or persistence cannot be read.
    pub fn list_jira_project_bindings(&self) -> Result<Vec<JiraProjectBinding>, TaskStoreError> {
        let hive_id = self.local_hive_identity()?.hive.id;
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT id, project_id, project_key, project_name, scope, hive_id, apiary_id,
                    access_verified, workflow_mapped, auto_sync_assigned, confirm_resolution
             FROM jira_project_bindings WHERE hive_id = ?1
             ORDER BY project_name COLLATE NOCASE, project_key",
        )?;
        statement
            .query_map([hive_id.to_string()], jira_binding_from_row)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Gets one Jira project binding by durable local identity.
    ///
    /// # Errors
    ///
    /// Returns an error when the binding does not exist or persistence fails.
    pub fn get_jira_project_binding(
        &self,
        id: JiraProjectBindingId,
    ) -> Result<JiraProjectBinding, TaskStoreError> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT id, project_id, project_key, project_name, scope, hive_id, apiary_id,
                        access_verified, workflow_mapped, auto_sync_assigned, confirm_resolution
                 FROM jira_project_bindings WHERE id = ?1",
                [id.to_string()],
                jira_binding_from_row,
            )
            .optional()?
            .ok_or(TaskStoreError::JiraProjectBindingNotFound)
    }

    /// Controls whether open Jira issues assigned to the connected operator are
    /// automatically synchronized into this Hive.
    ///
    /// # Errors
    ///
    /// Returns an error when the project binding does not exist or the database
    /// cannot persist or reload the setting.
    pub fn set_jira_auto_sync_assigned(
        &self,
        id: JiraProjectBindingId,
        enabled: bool,
    ) -> Result<JiraProjectBinding, TaskStoreError> {
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE jira_project_bindings
             SET auto_sync_assigned = ?2, updated_at = unixepoch()
             WHERE id = ?1",
            params![id.to_string(), enabled],
        )?;
        drop(connection);
        if changed != 1 {
            return Err(TaskStoreError::JiraProjectBindingNotFound);
        }
        self.get_jira_project_binding(id)
    }

    /// Controls whether resolving this project's tickets waits for the
    /// operator (ADR 0120). Applies to completions from now on: turning it off
    /// does not release resolutions already waiting.
    ///
    /// # Errors
    ///
    /// Returns an error when the project binding does not exist or the database
    /// cannot persist or reload the setting.
    pub fn set_jira_confirm_resolution(
        &self,
        id: JiraProjectBindingId,
        enabled: bool,
    ) -> Result<JiraProjectBinding, TaskStoreError> {
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE jira_project_bindings
             SET confirm_resolution = ?2, updated_at = unixepoch()
             WHERE id = ?1",
            params![id.to_string(), enabled],
        )?;
        drop(connection);
        if changed != 1 {
            return Err(TaskStoreError::JiraProjectBindingNotFound);
        }
        self.get_jira_project_binding(id)
    }

    /// Atomically replaces the complete workflow mapping for a project.
    ///
    /// # Errors
    ///
    /// Returns an error when the mapping or binding is invalid or persistence fails.
    pub fn replace_jira_status_mappings(
        &self,
        binding_id: JiraProjectBindingId,
        mappings: &[JiraStatusMapping],
    ) -> Result<Vec<JiraStatusMapping>, TaskStoreError> {
        validate_mappings(mappings)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let exists = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM jira_project_bindings WHERE id = ?1)",
            [binding_id.to_string()],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            return Err(TaskStoreError::JiraProjectBindingNotFound);
        }
        transaction.execute(
            "DELETE FROM jira_status_mappings WHERE binding_id = ?1",
            [binding_id.to_string()],
        )?;
        for mapping in mappings {
            transaction.execute(
                "INSERT INTO jira_status_mappings (
                     binding_id, jira_status_id, jira_status_name, task_state
                 ) VALUES (?1, ?2, ?3, ?4)",
                params![
                    binding_id.to_string(),
                    mapping.jira_status_id.trim(),
                    mapping.jira_status_name.trim(),
                    mapping.task_state.to_string(),
                ],
            )?;
        }
        transaction.execute(
            "UPDATE jira_project_bindings
             SET workflow_mapped = 1, updated_at = unixepoch() WHERE id = ?1",
            [binding_id.to_string()],
        )?;
        transaction.commit()?;
        drop(connection);
        self.list_jira_status_mappings(binding_id)
    }

    /// Lists the explicit status mapping for one Jira project binding.
    ///
    /// # Errors
    ///
    /// Returns an error when the binding does not exist or persistence fails.
    pub fn list_jira_status_mappings(
        &self,
        binding_id: JiraProjectBindingId,
    ) -> Result<Vec<JiraStatusMapping>, TaskStoreError> {
        self.get_jira_project_binding(binding_id)?;
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT jira_status_id, jira_status_name, task_state
             FROM jira_status_mappings WHERE binding_id = ?1
             ORDER BY jira_status_name COLLATE NOCASE, jira_status_id",
        )?;
        statement
            .query_map([binding_id.to_string()], |row| {
                let state = TaskState::from_str(&row.get::<_, String>(2)?)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                Ok(JiraStatusMapping {
                    jira_status_id: row.get(0)?,
                    jira_status_name: row.get(1)?,
                    task_state: state,
                })
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Applies one bounded Jira snapshot atomically. Remote issue identity and mapped
    /// workflow state are canonical; Swarm-owned assignment, notes, and evidence survive.
    /// A description edited in Jira reaches the task only while nobody holds it
    /// (ADR 0133); see `sync_issue_description`.
    ///
    /// # Errors
    ///
    /// Returns an error when the snapshot, workflow mapping, or worker is invalid, or
    /// when the atomic persistence operation fails.
    #[allow(clippy::too_many_lines)]
    pub fn sync_jira_issues(
        &self,
        binding_id: JiraProjectBindingId,
        issues: &[JiraIssueSnapshot<'_>],
    ) -> Result<Vec<Task>, TaskStoreError> {
        if issues.len() > MAX_ISSUES_PER_SYNC || issues.iter().any(|issue| !valid_issue(issue)) {
            return Err(TaskStoreError::InvalidJiraProject);
        }
        if issues.is_empty() {
            return Ok(Vec::new());
        }
        let binding = self.get_jira_project_binding(binding_id)?;
        if !binding.access_verified || !binding.workflow_mapped {
            return Err(TaskStoreError::InvalidJiraWorkflowMapping);
        }
        let states = self
            .list_jira_status_mappings(binding_id)?
            .into_iter()
            .map(|mapping| (mapping.jira_status_id, mapping.task_state))
            .collect::<HashMap<_, _>>();
        let mut issue_ids = HashSet::new();
        if !issues
            .iter()
            .all(|issue| issue_ids.insert(issue.issue_id.trim().to_owned()))
        {
            return Err(TaskStoreError::InvalidJiraWorkflowMapping);
        }

        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let mut task_ids = Vec::with_capacity(issues.len());
        let mut tasks_changed = false;
        // The task schema still requires a non-empty execution location. Jira
        // intake has no repository yet, so keep an internal non-filesystem scope
        // until assignment replaces it with the selected worker's workspace.
        let unassigned_scope = format!("jira://project/{}", binding.project_id);
        for issue in issues {
            let issue_id = issue.issue_id.trim();
            // Local removal is durable even while Jira still returns the issue.
            // Preserve its identity link so subsequent imports cannot recreate it.
            let removed: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM jira_issue_links link
                 JOIN tasks task ON task.id = link.task_id
                 WHERE link.issue_id = ?1 AND task.removed_at IS NOT NULL)",
                [issue_id],
                |row| row.get(0),
            )?;
            if removed {
                continue;
            }
            let issue_key = issue.issue_key.trim();
            let summary = issue.summary.trim();
            let status_id = issue.status_id.trim();
            let status_name = issue.status_name.trim();
            // Dismissed work is outside synchronization, including subsequent
            // remote workflow changes. Only retained work needs a mapped state.
            // The transaction still rolls back the whole batch on a real gap.
            let target_state = *states
                .get(status_id)
                .ok_or(TaskStoreError::InvalidJiraWorkflowMapping)?;
            let existing = transaction
                .query_row(
                    "SELECT link.task_id, task.state, delivery.id, delivery.target_task_state,
                            link.jira_status_id
                     FROM jira_issue_links link
                     JOIN tasks task ON task.id = link.task_id
                     LEFT JOIN jira_transition_deliveries delivery
                       ON delivery.task_id = link.task_id AND delivery.state <> 'delivered'
                     WHERE link.issue_id = ?1",
                    [issue_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()?;
            let task_id = if let Some((
                task_id,
                previous_state,
                delivery_id,
                delivery_target,
                previous_status_id,
            )) = existing
            {
                let task_id = parse_domain_id::<TaskId>(&task_id)?;
                let previous_state = TaskState::from_str(&previous_state)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                let delivery_target = delivery_target
                    .map(|state| {
                        TaskState::from_str(&state).map_err(|_| rusqlite::Error::InvalidQuery)
                    })
                    .transpose()?;
                let remote_acknowledged = delivery_target == Some(target_state);
                if remote_acknowledged && let Some(delivery_id) = delivery_id.as_deref() {
                    transaction.execute(
                        "UPDATE jira_transition_deliveries
                         SET state = 'delivered', delivered_at = unixepoch(),
                             last_error = NULL, updated_at = unixepoch()
                         WHERE id = ?1 AND state <> 'delivered'",
                        [delivery_id],
                    )?;
                }
                let remote_changed = status_id != previous_status_id.trim();
                // A DECLINED RESOLUTION STAYS DECLINED. The operator chose to
                // leave the ticket open, so Jira moving it afterwards is not a
                // Swarm write that failed and must not come back as one to retry.
                if delivery_target.is_some()
                    && !remote_acknowledged
                    && remote_changed
                    && let Some(delivery_id) = delivery_id.as_deref()
                {
                    transaction.execute(
                        "UPDATE jira_transition_deliveries
                             SET state = 'conflict', last_error = 'remote_state_changed',
                                 updated_at = unixepoch()
                             WHERE id = ?1 AND state NOT IN ('delivered','declined')",
                        [delivery_id],
                    )?;
                }
                // A HELD RESOLUTION ENDS WHEN JIRA MOVES THE TICKET ITSELF
                // (ADR 0120), whichever outstanding row the read above picked.
                // Resolved by hand is the write already made; any other move
                // makes it stale, exactly as for a write that was sent.
                if remote_changed {
                    let resolved = target_state == TaskState::Completed;
                    transaction.execute(
                        "UPDATE jira_transition_deliveries
                         SET state = CASE WHEN ?2 THEN 'delivered' ELSE 'conflict' END,
                             delivered_at = CASE WHEN ?2 THEN unixepoch() END,
                             last_error = CASE WHEN ?2 THEN NULL ELSE 'remote_state_changed' END,
                             updated_at = unixepoch()
                         WHERE task_id = ?1 AND state = 'held'",
                        params![task_id.to_string(), resolved],
                    )?;
                }
                // Setting a task aside leaves its ticket in progress (ADR
                // 0270), so a ticket nobody moved does not start it again.
                let set_aside = previous_state == TaskState::Ready
                    && target_state == TaskState::Active
                    && !remote_changed
                    && crate::set_aside::set_aside(&transaction, task_id)?.is_some();
                // A state no ticket can say is not news from Jira when the ticket
                // is where it was, or moved only by this Hive's own write.
                let held_here =
                    !jira_can_hold(previous_state) && (!remote_changed || remote_acknowledged);
                let synchronized_state = if set_aside
                    || held_here
                    || (delivery_target.is_some() && !remote_acknowledged && !remote_changed)
                {
                    previous_state
                } else {
                    target_state
                };
                let changed = transaction.execute(
                    "UPDATE tasks SET title = ?2, state = ?3, updated_at = unixepoch()
                     WHERE id = ?1 AND (title <> ?2 OR state <> ?3)",
                    params![task_id.to_string(), summary, synchronized_state.to_string()],
                )?;
                tasks_changed |= changed > 0;
                tasks_changed |= sync_issue_description(
                    &transaction,
                    task_id,
                    issue_id,
                    issue_key,
                    issue.description.trim(),
                    synchronized_state,
                )?;
                if previous_state != synchronized_state {
                    transaction.execute(
                        "INSERT INTO task_activity (
                                 task_id, kind, from_state, to_state, note, actor_kind
                             ) VALUES (?1, 'state_changed', ?2, ?3, ?4, 'jira')",
                        params![
                            task_id.to_string(),
                            previous_state.to_string(),
                            synchronized_state.to_string(),
                            format!("Synchronized from Jira {issue_key}"),
                        ],
                    )?;
                    if matches!(
                        synchronized_state,
                        TaskState::Completed | TaskState::Abandoned
                    ) {
                        crate::decisions::withdraw_command_requests_of_closed_task(
                            &transaction,
                            task_id,
                        )?;
                    }
                }
                task_id
            } else {
                let task_id = TaskId::new();
                transaction.execute(
                    // ⚠️ PRIORITY IS WRITTEN HERE AND NOWHERE ELSE. A re-sync
                    // of an issue we already hold must NOT touch it: if Queen
                    // or the operator has re-ranked an imported task locally,
                    // letting an upstream default overwrite that would destroy
                    // a deliberate judgement, which is the same class of error
                    // as an agent editing an operator's answer. The update path
                    // above deliberately leaves priority alone.
                    "INSERT INTO tasks (
                         id, hive_id, title, description, priority, workspace, state, position
                     ) VALUES (?1, ?2, ?3, ?4, ?7, ?5, ?6,
                         COALESCE((SELECT MAX(position) + 1 FROM tasks WHERE hive_id = ?2), 0))",
                    params![
                        task_id.to_string(),
                        binding.hive_id.to_string(),
                        summary,
                        issue.description.trim(),
                        unassigned_scope,
                        target_state.to_string(),
                        issue.priority.to_string(),
                    ],
                )?;
                transaction.execute(
                    "INSERT INTO task_activity (task_id, kind, to_state, note, actor_kind)
                     VALUES (?1, 'created', ?2, ?3, 'jira')",
                    params![
                        task_id.to_string(),
                        target_state.to_string(),
                        format!("Imported from Jira {issue_key}"),
                    ],
                )?;
                tasks_changed = true;
                task_id
            };
            transaction.execute(
                "INSERT INTO jira_issue_links (
                     issue_id, issue_key, binding_id, task_id, jira_status_id, jira_status_name,
                     jira_assignee_account_id, jira_assignee_name, remote_updated_at,
                     jira_description, jira_reporter_name
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(issue_id) DO UPDATE SET
                     issue_key = excluded.issue_key,
                     binding_id = excluded.binding_id,
                     jira_status_id = excluded.jira_status_id,
                     jira_status_name = excluded.jira_status_name,
                     jira_assignee_account_id = excluded.jira_assignee_account_id,
                     jira_assignee_name = excluded.jira_assignee_name,
                     remote_updated_at = excluded.remote_updated_at,
                     jira_description = excluded.jira_description,
                     jira_reporter_name = excluded.jira_reporter_name,
                     last_synced_at = unixepoch()",
                params![
                    issue_id,
                    issue_key,
                    binding_id.to_string(),
                    task_id.to_string(),
                    status_id,
                    status_name,
                    issue.assignee_account_id.map(str::trim),
                    issue.assignee_name.map(str::trim),
                    issue.remote_updated_at.trim(),
                    issue.description.trim(),
                    issue
                        .reporter_name
                        .map(str::trim)
                        .filter(|name| !name.is_empty()),
                ],
            )?;
            task_ids.push(task_id);
        }
        if tasks_changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        drop(connection);
        task_ids.into_iter().map(|id| self.get_task(id)).collect()
    }

    /// Lists durable Jira issue identities already linked to local tasks.
    ///
    /// # Errors
    ///
    /// Returns an error when the binding does not exist or persistence fails.
    pub fn list_jira_issue_links(
        &self,
        binding_id: JiraProjectBindingId,
    ) -> Result<Vec<JiraIssueLink>, TaskStoreError> {
        self.get_jira_project_binding(binding_id)?;
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT issue_id, issue_key, binding_id, task_id, jira_status_id, jira_status_name,
                    jira_assignee_account_id, jira_assignee_name, remote_updated_at, last_synced_at
             FROM jira_issue_links WHERE binding_id = ?1 ORDER BY issue_key",
        )?;
        statement
            .query_map([binding_id.to_string()], jira_issue_link_from_row)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Finds the durable Jira identity attached to one local task.
    ///
    /// # Errors
    ///
    /// Returns an error when persistence cannot be read.
    pub fn jira_issue_link_for_task(
        &self,
        task_id: TaskId,
    ) -> Result<Option<JiraIssueLink>, TaskStoreError> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT issue_id, issue_key, binding_id, task_id, jira_status_id, jira_status_name,
                        jira_assignee_account_id, jira_assignee_name, remote_updated_at, last_synced_at
                 FROM jira_issue_links WHERE task_id = ?1",
                [task_id.to_string()],
                jira_issue_link_from_row,
            )
            .optional()
            .map_err(Into::into)
    }

    /// Jira's current description for each of these tasks that kept its own
    /// when Jira's text changed under a worker (ADR 0133), in one read.
    ///
    /// A task whose description has since been made to match Jira's is left
    /// out, so editing the brief to adopt the change settles it without
    /// waiting for another sync.
    ///
    /// # Errors
    ///
    /// Returns an error when persistence cannot be read.
    pub fn unapplied_jira_descriptions(
        &self,
        ids: &[TaskId],
    ) -> Result<HashMap<TaskId, JiraDescriptionChange>, TaskStoreError> {
        let mut changes = HashMap::new();
        if ids.is_empty() {
            return Ok(changes);
        }
        let connection = self.connection()?;
        let placeholders = vec!["?"; ids.len()].join(",");
        let mut statement = connection.prepare(&format!(
            "SELECT link.task_id, link.issue_key, link.jira_description,
                    link.jira_description_unapplied_at
             FROM jira_issue_links link
             JOIN tasks task ON task.id = link.task_id
             WHERE link.task_id IN ({placeholders})
               AND link.jira_description_unapplied_at IS NOT NULL
               AND link.jira_description <> task.description"
        ))?;
        let bound = ids.iter().map(ToString::to_string).collect::<Vec<_>>();
        let rows = statement.query_map(rusqlite::params_from_iter(bound.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                JiraDescriptionChange {
                    issue_key: row.get(1)?,
                    description: row.get(2)?,
                    seen_at: row.get(3)?,
                },
            ))
        })?;
        for row in rows {
            let (task_id, change) = row?;
            changes.insert(parse_domain_id::<TaskId>(&task_id)?, change);
        }
        Ok(changes)
    }

    /// Records a Jira transition that completed successfully before the local task moved.
    ///
    /// # Errors
    ///
    /// Returns an error when the task is not linked to Jira or status metadata is invalid.
    pub fn update_jira_issue_link_status(
        &self,
        task_id: TaskId,
        status_id: &str,
        status_name: &str,
    ) -> Result<(), TaskStoreError> {
        let status_id = status_id.trim();
        let status_name = status_name.trim();
        if status_id.is_empty()
            || status_id.len() > MAX_STATUS_ID_BYTES
            || status_name.is_empty()
            || status_name.len() > MAX_STATUS_NAME_BYTES
        {
            return Err(TaskStoreError::InvalidJiraWorkflowMapping);
        }
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE jira_issue_links
             SET jira_status_id = ?2, jira_status_name = ?3, last_synced_at = unixepoch()
             WHERE task_id = ?1",
            params![task_id.to_string(), status_id, status_name],
        )?;
        if changed == 0 {
            return Err(TaskStoreError::NotFound);
        }
        Ok(())
    }

    /// Atomically claims a bounded batch of durable Jira workflow updates.
    ///
    /// # Errors
    /// Returns a persistence or data-integrity error.
    pub fn claim_jira_transitions(
        &self,
        now: i64,
    ) -> Result<Vec<JiraTransitionDispatch>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let candidates = {
            // A ticket does not resolve ahead of the answer its requester is
            // waiting for (ADR 0177): while a drafted reply is unposted, the
            // resolution waits, and goes once the reply lands or is dropped.
            let mut statement = transaction.prepare(concat!(
                "SELECT delivery.id, delivery.task_id, link.issue_key,
                        delivery.target_task_state
                 FROM jira_transition_deliveries delivery
                 JOIN jira_issue_links link ON link.task_id = delivery.task_id
                 WHERE delivery.state = 'queued' AND delivery.available_at <= ?1
                   AND delivery.attempts < ?2
                   AND NOT (delivery.target_task_state = 'completed' AND EXISTS (
                       SELECT 1 FROM jira_reply_drafts draft
                       WHERE draft.task_id = delivery.task_id AND ",
                crate::jira_replies::jira_reply_owed!(),
                "))
                 ORDER BY delivery.updated_at, delivery.id LIMIT ?3"
            ))?;
            statement
                .query_map(
                    params![now, MAX_TRANSITION_ATTEMPTS, MAX_TRANSITION_CLAIMS],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            parse_domain_id::<TaskId>(&row.get::<_, String>(1)?)?,
                            row.get::<_, String>(2)?,
                            TaskState::from_str(&row.get::<_, String>(3)?)
                                .map_err(|_| rusqlite::Error::InvalidQuery)?,
                        ))
                    },
                )?
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut deliveries = Vec::with_capacity(candidates.len());
        for (id, task_id, issue_key, target_task_state) in candidates {
            let target_status_ids = {
                let mut statement = transaction.prepare(
                    "SELECT mapping.jira_status_id
                     FROM jira_issue_links link
                     JOIN jira_status_mappings mapping ON mapping.binding_id = link.binding_id
                     WHERE link.task_id = ?1 AND mapping.task_state = ?2
                     ORDER BY mapping.jira_status_name COLLATE NOCASE, mapping.jira_status_id",
                )?;
                statement
                    .query_map(
                        params![task_id.to_string(), target_task_state.to_string()],
                        |row| row.get(0),
                    )?
                    .collect::<Result<Vec<String>, _>>()?
            };
            if target_status_ids.is_empty() {
                // Skipped, not fatal. Returning an error here aborted the whole
                // claim batch, so a single unmapped task also stopped every
                // other Jira transition from being delivered — the same freeze
                // one layer down.
                // `conflict` rather than a new state: it already means "this
                // write could not be applied as intended", it is already
                // surfaced, and the existing retry path is exactly what the
                // operator needs once they have added the mapping in Settings.
                transaction.execute(
                    "UPDATE jira_transition_deliveries
                     SET state = 'conflict', last_error = 'workflow_state_not_mapped',
                         updated_at = ?2
                     WHERE id = ?1 AND state = 'queued'",
                    params![id, now],
                )?;
                continue;
            }
            let changed = transaction.execute(
                "UPDATE jira_transition_deliveries
                 SET state = 'dispatching', attempts = attempts + 1,
                     attempted_at = ?2, updated_at = ?2
                 WHERE id = ?1 AND state = 'queued' AND attempts < ?3",
                params![id, now, MAX_TRANSITION_ATTEMPTS],
            )?;
            if changed != 1 {
                return Err(TaskStoreError::IntegrityFailure(
                    "Jira transition claim lost atomic ownership".into(),
                ));
            }
            deliveries.push(JiraTransitionDispatch {
                id,
                task_id,
                issue_key,
                target_task_state,
                target_status_ids,
            });
        }
        if !deliveries.is_empty() {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(deliveries)
    }

    /// Records a Jira workflow update that Jira acknowledged.
    ///
    /// # Errors
    /// Returns an error for invalid status metadata, a lost claim, or persistence failure.
    pub fn complete_jira_transition(
        &self,
        id: &str,
        status_id: &str,
        status_name: &str,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let status_id = status_id.trim();
        let status_name = status_name.trim();
        if status_id.is_empty()
            || status_id.len() > MAX_STATUS_ID_BYTES
            || status_name.is_empty()
            || status_name.len() > MAX_STATUS_NAME_BYTES
        {
            return Err(TaskStoreError::InvalidJiraWorkflowMapping);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let task_id = transaction
            .query_row(
                "SELECT task_id FROM jira_transition_deliveries
                 WHERE id = ?1 AND state = 'dispatching'",
                [id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(task_id) = task_id else {
            return Ok(false);
        };
        transaction.execute(
            "UPDATE jira_issue_links SET jira_status_id = ?2, jira_status_name = ?3,
                 last_synced_at = ?4 WHERE task_id = ?1",
            params![task_id, status_id, status_name, now],
        )?;
        let changed = transaction.execute(
            "UPDATE jira_transition_deliveries
             SET state = 'delivered', delivered_at = ?2, last_error = NULL, updated_at = ?2
             WHERE id = ?1 AND state = 'dispatching'",
            params![id, now],
        )? == 1;
        if changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Records a retryable, conflicting, or ambiguous Jira delivery outcome.
    ///
    /// # Errors
    /// Returns a persistence or data-integrity error.
    pub fn fail_jira_transition(
        &self,
        id: &str,
        now: i64,
        failure: JiraTransitionFailure,
        error_code: &str,
    ) -> Result<bool, TaskStoreError> {
        let error_code = error_code.trim();
        if error_code.is_empty()
            || error_code.len() > 128
            || error_code.chars().any(char::is_control)
        {
            return Err(TaskStoreError::InvalidJiraWorkflowMapping);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let attempts = transaction
            .query_row(
                "SELECT attempts FROM jira_transition_deliveries
                 WHERE id = ?1 AND state = 'dispatching'",
                [id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let Some(attempts) = attempts else {
            return Ok(false);
        };
        let (state, available_at) = match failure {
            JiraTransitionFailure::Retryable if attempts < MAX_TRANSITION_ATTEMPTS => (
                "queued",
                now.saturating_add(30_i64.saturating_mul(attempts.max(1))),
            ),
            JiraTransitionFailure::Retryable | JiraTransitionFailure::Conflict => ("conflict", now),
            JiraTransitionFailure::Uncertain => ("uncertain", now),
        };
        let changed = transaction.execute(
            "UPDATE jira_transition_deliveries
             SET state = ?2, available_at = ?3, last_error = ?4, updated_at = ?5
             WHERE id = ?1 AND state = 'dispatching'",
            params![id, state, available_at, error_code, now],
        )? == 1;
        if changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Converts crash-interrupted Jira requests into explicit uncertainty.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn recover_inflight_jira_transitions(&self) -> Result<usize, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE jira_transition_deliveries
             SET state = 'uncertain', last_error = 'delivery_interrupted', updated_at = unixepoch()
             WHERE state = 'dispatching'",
            [],
        )?;
        if changed > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Requeues one explicitly conflicting or uncertain Jira update for operator retry.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn retry_jira_transition(&self, task_id: TaskId) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE jira_transition_deliveries
             SET state = 'queued', attempts = 0, available_at = unixepoch(),
                 attempted_at = NULL, last_error = NULL, updated_at = unixepoch()
             WHERE id = (
                 SELECT id FROM jira_transition_deliveries
                 WHERE task_id = ?1 AND state IN ('conflict','uncertain')
                 ORDER BY updated_at DESC, id DESC LIMIT 1
             )",
            [task_id.to_string()],
        )? == 1;
        if changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Completed tasks whose Jira resolution waits for the operator, oldest
    /// first (ADR 0120). The same rows the Needs-you count reads.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn held_jira_resolutions(&self) -> Result<Vec<HeldJiraResolution>, TaskStoreError> {
        let connection = self.connection()?;
        // A drafted reply's card stands in for this one (ADR 0177): it posts
        // the reply and resolves in one press, so the ticket is not resolved
        // ahead of the answer the requester is waiting for.
        let mut statement = connection.prepare(concat!(
            "SELECT task.id, link.issue_key, COALESCE(binding.project_name, ''), task.title,
                    delivery.updated_at,
                    (SELECT MAX(comment.delivered_at) FROM jira_comment_deliveries comment
                     WHERE comment.task_id = task.id AND comment.state = 'delivered'
                       AND comment.staff_only = 0),
                    (SELECT activity.note FROM task_activity activity
                     WHERE activity.task_id = task.id AND activity.kind = 'state_changed'
                       AND activity.to_state = 'review' AND activity.note <> ''
                     ORDER BY activity.sequence DESC LIMIT 1),
                    (SELECT comment.body FROM jira_comment_deliveries comment
                     WHERE comment.task_id = task.id AND comment.state = 'delivered'
                       AND comment.staff_only = 0
                     ORDER BY comment.delivered_at DESC, comment.id DESC LIMIT 1)
             FROM jira_transition_deliveries delivery
             JOIN tasks task ON task.id = delivery.task_id
             JOIN jira_issue_links link ON link.task_id = task.id
             LEFT JOIN jira_project_bindings binding ON binding.id = link.binding_id
             WHERE delivery.state = 'held' AND task.state = 'completed'
               AND task.removed_at IS NULL AND NOT EXISTS (
                   SELECT 1 FROM jira_reply_drafts draft WHERE draft.task_id = task.id AND ",
            crate::jira_replies::jira_reply_owed!(),
            ") AND NOT ",
            // Nor while its fix is not live (ADR 0347).
            crate::ticket_work::ticket_not_ready!("task.id"),
            " ORDER BY delivery.updated_at, task.id LIMIT ?1"
        ))?;
        statement
            .query_map([MAX_HELD_RESOLUTIONS_LISTED], |row| {
                Ok(HeldJiraResolution {
                    task_id: parse_domain_id(&row.get::<_, String>(0)?)?,
                    issue_key: row.get(1)?,
                    project_name: row.get(2)?,
                    title: row.get(3)?,
                    held_since: row.get(4)?,
                    last_reply_at: row.get(5)?,
                    handoff: row.get(6)?,
                    last_reply: row.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Releases a held resolution to Jira: the operator confirmed it.
    ///
    /// Returns false when nothing was waiting, so a second press, or one
    /// racing a sync that already settled it, changes nothing.
    ///
    /// # Errors
    /// `TicketWorkNotLive` while the ticket's fix is not live (ADR 0347); a
    /// persistence error.
    pub fn confirm_jira_resolution(&self, task_id: TaskId) -> Result<bool, TaskStoreError> {
        self.settle_held_resolution(
            task_id,
            "queued",
            "the operator confirmed it, so Swarm is resolving it in Jira",
        )
    }

    /// Drops a held resolution: the operator chose to leave the ticket open.
    /// The task stays completed here and nothing is written to Jira.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn leave_jira_ticket_open(&self, task_id: TaskId) -> Result<bool, TaskStoreError> {
        self.settle_held_resolution(
            task_id,
            "declined",
            "the operator chose to leave it open, so Swarm will not resolve it",
        )
    }

    fn settle_held_resolution(
        &self,
        task_id: TaskId,
        state: &str,
        outcome: &str,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let issue_key = transaction
            .query_row(
                "SELECT link.issue_key FROM jira_transition_deliveries delivery
                 JOIN jira_issue_links link ON link.task_id = delivery.task_id
                 WHERE delivery.task_id = ?1 AND delivery.state = 'held'",
                [task_id.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(issue_key) = issue_key else {
            return Ok(false);
        };
        if state == "queued" {
            crate::ticket_work::ensure_live(&transaction, task_id)?;
        }
        transaction.execute(
            "UPDATE jira_transition_deliveries
             SET state = ?2, available_at = unixepoch(), updated_at = unixepoch()
             WHERE task_id = ?1 AND state = 'held'",
            params![task_id.to_string(), state],
        )?;
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind)
             VALUES (?1, 'details_updated', ?2, 'operator')",
            params![
                task_id.to_string(),
                format!("Resolving {issue_key} waited for the operator: {outcome}.")
            ],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(true)
    }

    /// Returns the latest unresolved outbound Jira state for one task.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn jira_transition_state_for_task(
        &self,
        task_id: TaskId,
    ) -> Result<Option<String>, TaskStoreError> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT state FROM jira_transition_deliveries
                 WHERE task_id = ?1 AND state <> 'delivered'
                 ORDER BY updated_at DESC, id DESC LIMIT 1",
                [task_id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    /// Queues the operator's own Jira comment for durable delivery.
    ///
    /// # Errors
    ///
    /// Returns an error when the comment is invalid, the task has no Jira issue
    /// link, or the database transaction cannot be completed.
    pub fn queue_jira_comment(
        &self,
        task_id: TaskId,
        body: &str,
        staff_only: bool,
    ) -> Result<String, TaskStoreError> {
        self.queue_comment_by(task_id, body, staff_only, None)
    }

    /// Queues an agent's staff-only note. ⚠️ THE ONLY WAY AN AGENT REACHES A
    /// TICKET: words other people read are posted by the operator's press
    /// (ADR 0364), so an agent has no call that takes them.
    ///
    /// # Errors
    /// As [`Self::queue_jira_comment`].
    pub fn queue_jira_staff_note(
        &self,
        task_id: TaskId,
        body: &str,
        by: swarm_domain::WorkerId,
    ) -> Result<String, TaskStoreError> {
        self.queue_comment_by(task_id, body, true, Some(by))
    }

    fn queue_comment_by(
        &self,
        task_id: TaskId,
        body: &str,
        staff_only: bool,
        by: Option<swarm_domain::WorkerId>,
    ) -> Result<String, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let id = queue_comment_in(&transaction, task_id, body, staff_only)?;
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
             VALUES (?1, 'details_updated', ?2, ?3, ?4)",
            params![
                task_id.to_string(),
                if staff_only {
                    "Staff-only Jira note queued"
                } else {
                    "Jira comment queued"
                },
                if by.is_some() { "worker" } else { "operator" },
                by.map(|id| id.to_string()),
            ],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(id)
    }

    /// One comment's delivery state and the last error Jira gave, if it has one.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn jira_comment_delivery(
        &self,
        id: &str,
    ) -> Result<Option<(String, Option<String>)>, TaskStoreError> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT state, last_error FROM jira_comment_deliveries WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(Into::into)
    }

    /// Atomically claims a bounded batch of queued Jira comments.
    ///
    /// # Errors
    ///
    /// Returns an error when the queued comments cannot be read or atomically
    /// moved into the dispatching state.
    pub fn claim_jira_comments(
        &self,
        now: i64,
    ) -> Result<Vec<JiraCommentDispatch>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let candidates = {
            let mut statement = transaction.prepare(
                "SELECT delivery.id, delivery.task_id, link.issue_key, delivery.body,
                        delivery.staff_only
                 FROM jira_comment_deliveries delivery
                 JOIN jira_issue_links link ON link.task_id = delivery.task_id
                 WHERE delivery.state = 'queued' AND delivery.available_at <= ?1
                   AND delivery.attempts < 3
                 ORDER BY delivery.created_at, delivery.id LIMIT 16",
            )?;
            statement
                .query_map([now], |row| {
                    Ok(JiraCommentDispatch {
                        id: row.get(0)?,
                        task_id: parse_domain_id(&row.get::<_, String>(1)?)?,
                        issue_key: row.get(2)?,
                        body: row.get(3)?,
                        staff_only: row.get(4)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        for delivery in &candidates {
            let changed = transaction.execute(
                "UPDATE jira_comment_deliveries
                 SET state = 'dispatching', attempts = attempts + 1,
                     attempted_at = ?2, updated_at = ?2
                 WHERE id = ?1 AND state = 'queued' AND attempts < 3",
                params![delivery.id, now],
            )?;
            if changed != 1 {
                return Err(TaskStoreError::IntegrityFailure(
                    "Jira comment claim lost atomic ownership".into(),
                ));
            }
        }
        if !candidates.is_empty() {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(candidates)
    }

    /// Marks a claimed Jira comment as delivered.
    ///
    /// # Errors
    ///
    /// Returns an error when the delivery record cannot be read or updated.
    pub fn complete_jira_comment(&self, id: &str, now: i64) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let task_id = transaction
            .query_row(
                "SELECT task_id FROM jira_comment_deliveries
                 WHERE id = ?1 AND state = 'dispatching'",
                [id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(task_id) = task_id else {
            return Ok(false);
        };
        let changed = transaction.execute(
            "UPDATE jira_comment_deliveries
             SET state = 'delivered', delivered_at = ?2, last_error = NULL, updated_at = ?2
             WHERE id = ?1 AND state = 'dispatching'",
            params![id, now],
        )? == 1;
        if changed {
            transaction.execute(
                "INSERT INTO task_activity (task_id, kind, note, actor_kind)
                 VALUES (?1, 'details_updated', 'Comment delivered to Jira', 'jira')",
                [task_id],
            )?;
            crate::jira_replies::release_resolution_after_reply(&transaction, id)?;
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Records a failed Jira comment delivery and schedules its next state.
    ///
    /// # Errors
    ///
    /// Returns an error when the delivery record cannot be read or updated.
    pub fn fail_jira_comment(
        &self,
        id: &str,
        now: i64,
        retryable: bool,
        error_code: &str,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let attempts = transaction
            .query_row(
                "SELECT attempts FROM jira_comment_deliveries
                 WHERE id = ?1 AND state = 'dispatching'",
                [id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let Some(attempts) = attempts else {
            return Ok(false);
        };
        let (state, available_at) = if retryable && attempts < 3 {
            (
                "queued",
                now.saturating_add(30_i64.saturating_mul(attempts.max(1))),
            )
        } else {
            ("conflict", now)
        };
        let changed = transaction.execute(
            "UPDATE jira_comment_deliveries
             SET state = ?2, available_at = ?3, last_error = ?4, updated_at = ?5
             WHERE id = ?1 AND state = 'dispatching'",
            params![id, state, available_at, error_code, now],
        )? == 1;
        if changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Marks comments left in flight by a stopped process as uncertain.
    ///
    /// # Errors
    ///
    /// Returns an error when the database cannot update the delivery records.
    pub fn recover_inflight_jira_comments(&self) -> Result<usize, TaskStoreError> {
        let connection = self.connection()?;
        connection
            .execute(
                "UPDATE jira_comment_deliveries
                 SET state = 'uncertain', last_error = 'delivery_interrupted', updated_at = unixepoch()
                 WHERE state = 'dispatching'",
                [],
            )
            .map_err(Into::into)
    }

    /// Returns the most recent undelivered Jira comment state for a task.
    ///
    /// # Errors
    ///
    /// Returns an error when the delivery state cannot be read from the database.
    pub fn jira_comment_state_for_task(
        &self,
        task_id: TaskId,
    ) -> Result<Option<String>, TaskStoreError> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT state FROM jira_comment_deliveries
                 WHERE task_id = ?1 AND state <> 'delivered'
                 ORDER BY updated_at DESC, id DESC LIMIT 1",
                [task_id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    /// Requeues conflicted or uncertain Jira comments for a task.
    ///
    /// # Errors
    ///
    /// Returns an error when the database cannot update the delivery records.
    pub fn retry_jira_comments(&self, task_id: TaskId) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE jira_comment_deliveries
             SET state = 'queued', attempts = 0, available_at = unixepoch(),
                 attempted_at = NULL, last_error = NULL, updated_at = unixepoch()
             WHERE task_id = ?1 AND state IN ('conflict','uncertain')",
            [task_id.to_string()],
        )?;
        Ok(changed > 0)
    }
}

/// Whether a ticket can say this state. The mapping an operator makes offers no
/// status for merged work waiting to ship or for work given up on, and neither
/// table can store one, so the ticket stays where it is until the task moves on.
const fn jira_can_hold(state: TaskState) -> bool {
    !matches!(state, TaskState::AwaitingRelease | TaskState::Abandoned)
}

pub(super) fn queue_jira_transition(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    target: TaskState,
    actor: &TaskActivityActor,
) -> Result<(), TaskStoreError> {
    if !jira_can_hold(target) {
        return Ok(());
    }
    let link = transaction
        .query_row(
            "SELECT link.binding_id, link.jira_status_id,
                    COALESCE(binding.confirm_resolution, 0)
             FROM jira_issue_links link
             LEFT JOIN jira_project_bindings binding ON binding.id = link.binding_id
             WHERE link.task_id = ?1",
            [task_id.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((binding_id, current_status_id, confirm_resolution)) = link else {
        return Ok(());
    };
    let target_status_ids = {
        let mut statement = transaction.prepare(
            "SELECT jira_status_id FROM jira_status_mappings
             WHERE binding_id = ?1 AND task_state = ?2",
        )?;
        statement
            .query_map(params![binding_id, target.to_string()], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?
    };
    // A missing mapping used to end the local transition here, inside the same
    // transaction as the local move — so one misconfigured Jira project stopped
    // thirteen tasks moving inside Swarm. No external configuration error should
    // be able to do that.
    //
    // The write is queued regardless and resolved at delivery, where a gap is
    // visible and fixable without freezing the Hive. The operator's ruling,
    // 2026-08-22.
    if !target_status_ids.is_empty()
        && target_status_ids
            .iter()
            .any(|status| status == &current_status_id)
    {
        return Ok(());
    }
    // A Jira write that has not landed yet must not stop the task moving here.
    //
    // This used to refuse the local transition outright while any delivery was
    // in flight, so a single Jira write stuck retrying froze that task inside
    // Swarm — the same shape as the mapping gap above, arriving one step later.
    // The operator's ruling, 2026-08-23: the local task moves and the Jira
    // write queues behind it.
    //
    // A queued write is superseded rather than joined, because Jira should end
    // at the task's newest state and not walk through every intermediate one. A
    // write already dispatching cannot be recalled, so the new state queues
    // behind it and lands after.
    //
    // ⚠️ RESOLVING A TICKET IS THE OPERATOR'S CALL WHERE THEY ASKED FOR IT
    // (ADR 0120). Every completion of a Jira-linked task used to resolve the
    // ticket, so a support request whose answer lived only in Swarm went to
    // Resolved with nothing posted on it, and the requester reopened it to ask.
    // The operator chose to confirm each one. On a binding that asks, a
    // completion anyone else made is HELD: the task completes here exactly as
    // before, and the Jira write waits for them. Their own completion is the
    // confirmation, so it is never held.
    //
    // Nor is a ticket resolved while its fix is not live, on any project
    // (ADR 0347): a task that found the cause completes, and its ticket waits
    // for the tasks that carry the fix.
    let held = target == TaskState::Completed
        && actor.kind != TaskActivityActorKind::Operator
        && (confirm_resolution || {
            crate::ticket_work::link(transaction, task_id)?;
            !crate::ticket_work::open_work(transaction, task_id)?.is_empty()
        });
    let state = if held { "held" } else { "queued" };
    // A held write is superseded like a queued one: it has not been sent, and
    // the newest state is the one Jira should end at. A queued write backing
    // off keeps its backoff; confirming a held one makes it available then.
    let superseded = transaction.execute(
        "UPDATE jira_transition_deliveries
         SET target_task_state = ?2, state = ?3, updated_at = unixepoch()
         WHERE task_id = ?1 AND state IN ('queued','held')",
        params![task_id.to_string(), target.to_string(), state],
    )?;
    if superseded > 0 {
        return Ok(());
    }
    // A delivery already dispatching cannot be superseded and cannot be joined:
    // a unique index allows one active write per task, so inserting beside it
    // would fail the constraint and take the local transition down with it —
    // the freeze this is meant to remove, arriving as a database error instead.
    //
    // The local move proceeds and this state is not queued. Jira is then behind
    // by one transition until the task moves again, which is a visible gap
    // rather than a stopped Hive. Narrow: it needs a transition to land in the
    // moment another is mid-flight.
    let dispatching: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM jira_transition_deliveries
         WHERE task_id = ?1 AND state = 'dispatching'",
        [task_id.to_string()],
        |row| row.get(0),
    )?;
    if dispatching > 0 {
        return Ok(());
    }
    // A held write is not in the send queue, so it neither counts against
    // this bound nor is refused by it. It is bounded instead by the unique
    // index: one outstanding write per task.
    let pending: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM jira_transition_deliveries
         WHERE state IN ('queued','dispatching')",
        [],
        |row| row.get(0),
    )?;
    if state == "queued" && pending >= MAX_PENDING_TRANSITIONS {
        // Still not a reason to stop the Hive. The queue being full is a Swarm
        // problem, not a statement about this task, and refusing the local move
        // would hand an internal backlog the power to freeze internal work.
        // Jira falls behind and the backlog is visible in the queue itself.
        return Ok(());
    }
    transaction.execute(
        "INSERT INTO jira_transition_deliveries (id, task_id, target_task_state, state)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            uuid::Uuid::now_v7().to_string(),
            task_id.to_string(),
            target.to_string(),
            state
        ],
    )?;
    Ok(())
}

/// Widens the Jira write queue so a resolution can wait for the operator
/// (ADR 0120): the per-binding setting, the 'held' and 'declined' states, and
/// the Needs-you kind that tells them one is waiting.
///
/// `SQLite` cannot alter a CHECK, so both tables are rebuilt. Each step is
/// guarded on the shape it changes rather than on the version alone, because
/// the migration tests rewind `user_version` without rewinding the tables.
pub(super) fn migrate_resolution_hold(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    let column_exists: bool = transaction.query_row(
        "SELECT EXISTS(
             SELECT 1 FROM pragma_table_info('jira_project_bindings')
             WHERE name = 'confirm_resolution'
         )",
        [],
        |row| row.get(0),
    )?;
    if !column_exists {
        transaction.execute_batch(
            "ALTER TABLE jira_project_bindings
                 ADD COLUMN confirm_resolution INTEGER NOT NULL DEFAULT 0
                 CHECK (confirm_resolution IN (0,1));",
        )?;
    }
    // Only a table that exists is rebuilt: copying from a missing one would
    // fail the whole upgrade over a queue the older migration restores.
    if table_sql_mentions(
        transaction,
        "jira_transition_deliveries",
        "target_task_state",
    )? && !table_sql_mentions(transaction, "jira_transition_deliveries", "'held'")?
    {
        transaction.execute_batch(
            "CREATE TABLE jira_transition_deliveries_held (
                 id TEXT PRIMARY KEY,
                 task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                 target_task_state TEXT NOT NULL CHECK (
                     target_task_state IN ('draft','ready','active','blocked','review','completed')
                 ),
                 state TEXT NOT NULL CHECK (
                     state IN ('queued','dispatching','held','delivered','declined',
                               'conflict','uncertain')
                 ),
                 attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0 AND attempts <= 3),
                 available_at INTEGER NOT NULL DEFAULT (unixepoch()),
                 attempted_at INTEGER,
                 delivered_at INTEGER,
                 last_error TEXT,
                 created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                 updated_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             INSERT INTO jira_transition_deliveries_held (
                 id, task_id, target_task_state, state, attempts, available_at,
                 attempted_at, delivered_at, last_error, created_at, updated_at
             )
             SELECT id, task_id, target_task_state, state, attempts, available_at,
                    attempted_at, delivered_at, last_error, created_at, updated_at
             FROM jira_transition_deliveries;
             DROP TABLE jira_transition_deliveries;
             ALTER TABLE jira_transition_deliveries_held RENAME TO jira_transition_deliveries;
             CREATE UNIQUE INDEX jira_transition_one_active_per_task
                 ON jira_transition_deliveries(task_id)
                 WHERE state IN ('queued','dispatching','held');
             CREATE INDEX jira_transition_delivery_queue
                 ON jira_transition_deliveries(state, available_at, updated_at);",
        )?;
    }
    if table_sql_mentions(transaction, "notification_deliveries", "'email_reply'")?
        && !table_sql_mentions(transaction, "notification_deliveries", "'jira_resolution'")?
    {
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
                     'email_reply','jira_resolution','test'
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

/// Keeps the description each linked issue last had in Jira (ADR 0133), so a
/// sync can tell Jira being edited apart from the task being edited here.
///
/// Backfilled from the task's own description. That is the copy taken at
/// import, unless someone has edited it on this board since, and either way it
/// is what the task says now. So an issue edited in Jira after import reads as
/// changed at the first sync after the upgrade, which is the backlog of stale
/// briefs this was written to clear.
pub(super) fn migrate_issue_descriptions(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    let present: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('jira_issue_links')
                       WHERE name = 'jira_description')",
        [],
        |row| row.get(0),
    )?;
    if !present {
        transaction.execute_batch(
            "ALTER TABLE jira_issue_links ADD COLUMN jira_description TEXT;
             ALTER TABLE jira_issue_links ADD COLUMN jira_description_unapplied_at INTEGER;
             UPDATE jira_issue_links SET jira_description = (
                 SELECT description FROM tasks WHERE tasks.id = jira_issue_links.task_id
             );",
        )?;
    }
    transaction.pragma_update(None, "user_version", version)
}

/// Brings a linked task's description up to Jira's (ADR 0133), and says
/// whether the task changed.
///
/// ⚠️ A TASK SOMEBODY HOLDS KEEPS ITS DESCRIPTION. The description governs
/// what the work is for, and rewriting it under a worker would change the job
/// without telling anyone. Only a task nobody has taken — Draft or Ready, no
/// worker — takes Jira's text. Any other task keeps its own, and Jira's is
/// listed beside it until the task is unrouted, closed or brought into line.
///
/// Acts only when Jira's text differs from what the last sync read, so an edit
/// made on this board survives every sync until Jira itself is edited again,
/// the same way a re-ranked priority does. A change kept back from a worker is
/// applied once the task is unrouted, without waiting for another Jira edit.
fn sync_issue_description(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    issue_id: &str,
    issue_key: &str,
    remote: &str,
    state: TaskState,
) -> rusqlite::Result<bool> {
    let (description, worker, last_read, unapplied) = transaction.query_row(
        "SELECT task.description, task.assigned_worker_id, link.jira_description,
                link.jira_description_unapplied_at
         FROM jira_issue_links link
         JOIN tasks task ON task.id = link.task_id
         WHERE link.issue_id = ?1",
        [issue_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        },
    )?;
    let edited_in_jira = last_read.as_deref() != Some(remote);
    if !edited_in_jira && unapplied.is_none() {
        return Ok(false);
    }
    let unrouted = worker.is_none() && matches!(state, TaskState::Draft | TaskState::Ready);
    if unrouted || description == remote {
        let refreshed = transaction.execute(
            "UPDATE tasks SET description = ?2, updated_at = unixepoch()
             WHERE id = ?1 AND description <> ?2",
            params![task_id.to_string(), remote],
        )? > 0;
        if refreshed {
            transaction.execute(
                "INSERT INTO task_activity (task_id, kind, note, actor_kind)
                 VALUES (?1, 'details_updated', ?2, 'jira')",
                params![
                    task_id.to_string(),
                    format!("Description refreshed from Jira {issue_key}")
                ],
            )?;
        }
        transaction.execute(
            "UPDATE jira_issue_links SET jira_description_unapplied_at = NULL
             WHERE issue_id = ?1",
            [issue_id],
        )?;
        return Ok(refreshed);
    }
    if !edited_in_jira {
        return Ok(false);
    }
    transaction.execute(
        "UPDATE jira_issue_links SET jira_description_unapplied_at = unixepoch()
         WHERE issue_id = ?1",
        [issue_id],
    )?;
    transaction.execute(
        "INSERT INTO task_activity (task_id, kind, note, actor_kind)
         VALUES (?1, 'details_updated', ?2, 'jira')",
        params![
            task_id.to_string(),
            format!(
                "Jira {issue_key}'s description changed; kept here because the task is taken \
                 or closed. Jira's text is listed beside it until the task is unrouted."
            )
        ],
    )?;
    Ok(true)
}

/// Validates one comment and queues it inside the caller's transaction.
///
/// The caller records who queued it: the operator's own comment and a reply
/// they posted from Needs you are different lines in the task's history.
pub(crate) fn queue_comment_in(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    body: &str,
    staff_only: bool,
) -> Result<String, TaskStoreError> {
    let body = body.trim();
    if body.is_empty() || body.len() > MAX_COMMENT_BYTES || body.chars().any(|c| c == '\0') {
        return Err(TaskStoreError::InvalidJiraComment);
    }
    let linked = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM jira_issue_links WHERE task_id = ?1)",
        [task_id.to_string()],
        |row| row.get::<_, bool>(0),
    )?;
    if !linked {
        return Err(TaskStoreError::NotFound);
    }
    let pending = transaction.query_row(
        "SELECT COUNT(*) FROM jira_comment_deliveries
         WHERE state IN ('queued','dispatching')",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    if pending >= MAX_PENDING_COMMENTS {
        return Err(TaskStoreError::JiraCommentQueueFull);
    }
    let id = uuid::Uuid::now_v7().to_string();
    transaction.execute(
        "INSERT INTO jira_comment_deliveries (id, task_id, body, state, staff_only)
         VALUES (?1, ?2, ?3, 'queued', ?4)",
        params![id, task_id.to_string(), body, staff_only],
    )?;
    Ok(id)
}

/// Which comments are notes for staff alone (ADR 0361). Every comment already
/// there was an ordinary one.
pub(crate) fn migrate_staff_only_comments(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    crate::add_column_once(
        transaction,
        "jira_comment_deliveries",
        "staff_only",
        "INTEGER NOT NULL DEFAULT 0 CHECK (staff_only IN (0, 1))",
        version,
    )
}

pub(crate) fn table_sql_mentions(
    transaction: &rusqlite::Transaction<'_>,
    table: &str,
    text: &str,
) -> rusqlite::Result<bool> {
    transaction
        .query_row(
            "SELECT COALESCE(instr(sql, ?2) > 0, 0) FROM sqlite_master
         WHERE type = 'table' AND name = ?1",
            params![table, text],
            |row| row.get(0),
        )
        .optional()
        .map(|found| found.unwrap_or(false))
}

fn jira_issue_link_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<JiraIssueLink> {
    Ok(JiraIssueLink {
        issue_id: row.get(0)?,
        issue_key: row.get(1)?,
        binding_id: parse_domain_id(&row.get::<_, String>(2)?)?,
        task_id: parse_domain_id(&row.get::<_, String>(3)?)?,
        jira_status_id: row.get(4)?,
        jira_status_name: row.get(5)?,
        jira_assignee_account_id: row.get(6)?,
        jira_assignee_name: row.get(7)?,
        remote_updated_at: row.get(8)?,
        last_synced_at: row.get(9)?,
    })
}

fn jira_binding_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<JiraProjectBinding> {
    Ok(JiraProjectBinding {
        id: parse_domain_id::<JiraProjectBindingId>(&row.get::<_, String>(0)?)?,
        project_id: row.get(1)?,
        project_key: row.get(2)?,
        project_name: row.get(3)?,
        scope: JiraProjectScope::from_str(&row.get::<_, String>(4)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        hive_id: parse_domain_id(&row.get::<_, String>(5)?)?,
        apiary_id: row
            .get::<_, Option<String>>(6)?
            .map(|value| parse_domain_id(&value))
            .transpose()?,
        access_verified: row.get(7)?,
        workflow_mapped: row.get(8)?,
        auto_sync_assigned: row.get(9)?,
        confirm_resolution: row.get(10)?,
    })
}

fn validate_project(
    id: &str,
    key: &str,
    name: &str,
    scope: JiraProjectScope,
    apiary_id: Option<ApiaryId>,
) -> Result<(), TaskStoreError> {
    let valid = !id.is_empty()
        && id.len() <= MAX_PROJECT_ID_BYTES
        && !key.is_empty()
        && key.len() <= MAX_PROJECT_KEY_BYTES
        && !name.is_empty()
        && name.len() <= MAX_PROJECT_NAME_BYTES
        && !id.chars().any(char::is_control)
        && !key.chars().any(char::is_control)
        && !name.chars().any(char::is_control)
        && matches!(
            (scope, apiary_id),
            (JiraProjectScope::Hive, None) | (JiraProjectScope::Apiary, Some(_))
        );
    if valid {
        Ok(())
    } else {
        Err(TaskStoreError::InvalidJiraProject)
    }
}

fn validate_mappings(mappings: &[JiraStatusMapping]) -> Result<(), TaskStoreError> {
    let mut ids = HashSet::new();
    let valid = !mappings.is_empty()
        && mappings.len() <= MAX_JIRA_STATUSES
        && mappings.iter().all(|mapping| {
            let id = mapping.jira_status_id.trim();
            let name = mapping.jira_status_name.trim();
            !id.is_empty()
                && id.len() <= MAX_STATUS_ID_BYTES
                && !name.is_empty()
                && name.len() <= MAX_STATUS_NAME_BYTES
                && !id.chars().any(char::is_control)
                && !name.chars().any(char::is_control)
                && ids.insert(id.to_owned())
        });
    if valid {
        Ok(())
    } else {
        Err(TaskStoreError::InvalidJiraWorkflowMapping)
    }
}

fn valid_issue(issue: &JiraIssueSnapshot<'_>) -> bool {
    let bounded = |value: &str, max: usize| {
        let value = value.trim();
        !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
    };
    bounded(issue.issue_id, MAX_ISSUE_ID_BYTES)
        && bounded(issue.issue_key, MAX_ISSUE_KEY_BYTES)
        && bounded(issue.summary, super::MAX_TASK_TITLE_BYTES)
        && issue.description.len() <= super::MAX_TASK_DESCRIPTION_BYTES
        && bounded(issue.status_id, MAX_STATUS_ID_BYTES)
        && bounded(issue.status_name, MAX_STATUS_NAME_BYTES)
        && bounded(issue.remote_updated_at, MAX_REMOTE_TIMESTAMP_BYTES)
        && issue
            .assignee_account_id
            .is_none_or(|value| value.len() <= 256 && !value.chars().any(char::is_control))
        && issue
            .assignee_name
            .is_none_or(|value| value.len() <= 240 && !value.chars().any(char::is_control))
}

#[cfg(test)]
pub(crate) mod tests {

    /// ⚠️ A RE-SYNC MUST NOT OVERWRITE A PRIORITY SOMEBODY SET DELIBERATELY.
    ///
    /// Jira's value is applied on FIRST IMPORT only. If Queen or the operator
    /// re-ranks an imported task locally, a later sync carrying the upstream
    /// default would destroy a deliberate human judgement and replace it with a
    /// value nobody chose — the same class of error as an agent editing an
    /// operator's answer, and it would be invisible because the task would still
    /// read as having *a* priority.
    ///
    /// BOTH HALVES ARE ASSERTED ON ONE TASK on purpose: that the import applies
    /// the mapped value, and that the identical snapshot re-synced afterwards
    /// leaves the local change alone. Testing only the first would pass on an
    /// implementation that overwrites on every sync.
    #[test]
    fn a_resync_leaves_a_locally_changed_priority_alone() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10009",
                project_key: "WWD",
                project_name: "WS: Website Development",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[JiraStatusMapping {
                    jira_status_id: "10040".into(),
                    jira_status_name: "To Do".into(),
                    task_state: TaskState::Ready,
                }],
            )
            .unwrap();
        let snapshot = |priority| JiraIssueSnapshot {
            issue_id: "20009",
            issue_key: "WWD-1",
            summary: "Contribution new D/CW",
            description: "",
            status_id: "10040",
            status_name: "To Do",
            assignee_account_id: None,
            assignee_name: None,
            reporter_name: None,
            remote_updated_at: "2026-08-13T13:00:00.000+0000",
            priority,
        };

        let imported = store
            .sync_jira_issues(binding.id, &[snapshot(TaskPriority::High)])
            .unwrap();
        let task = imported.first().expect("the issue imported");
        assert_eq!(
            task.priority,
            TaskPriority::High,
            "first import must carry what the reporting side considered important"
        );

        // Somebody re-ranks it on this board.
        store
            .update_task_details(
                task.id,
                &TaskDetailsUpdate {
                    priority: Some(TaskPriority::Urgent),
                    ..TaskDetailsUpdate::default()
                },
            )
            .unwrap();

        // Jira re-sends the SAME issue, still claiming High.
        store
            .sync_jira_issues(binding.id, &[snapshot(TaskPriority::High)])
            .unwrap();

        assert_eq!(
            store.get_task(task.id).unwrap().priority,
            TaskPriority::Urgent,
            "a re-sync must not overwrite a priority somebody set on this board"
        );
    }

    /// The operator's ruling, 2026-08-23: when a Jira write is held, the local
    /// task still moves.
    ///
    /// A pending write used to refuse the next local transition outright, so a
    /// single Jira write stuck retrying froze that task inside Swarm — the same
    /// freeze as a missing mapping, one step later.
    #[test]
    fn a_pending_jira_write_does_not_freeze_the_next_local_transition() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10009",
                project_key: "WWD",
                project_name: "WS: Website Development",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[JiraStatusMapping {
                    jira_status_id: "10040".into(),
                    jira_status_name: "To Do".into(),
                    task_state: TaskState::Ready,
                }],
            )
            .unwrap();
        let linked = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20009",
                    issue_key: "WWD-1",
                    summary: "Contribution new D/CW",
                    description: "",
                    status_id: "10040",
                    status_name: "To Do",
                    assignee_account_id: None,
                    assignee_name: None,
                    reporter_name: None,
                    remote_updated_at: "2026-08-18T12:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);
        let task = linked.id;

        // First move queues a Jira write.
        store.transition_task(task, TaskState::Blocked).unwrap();
        let queued: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM jira_transition_deliveries WHERE task_id = ?1 AND state = 'queued'",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(queued, 1);

        // Second move, while that write is still queued, must not be refused.
        store.transition_task(task, TaskState::Active).unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);

        // And Jira is told where the task ended up, not every step it took.
        let (count, target): (i64, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*), MAX(target_task_state) FROM jira_transition_deliveries
                 WHERE task_id = ?1 AND state = 'queued'",
                [task.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(count, 1, "the queued write is superseded, not joined");
        assert_eq!(target, "active");
    }

    #[test]
    fn an_unmapped_lifecycle_state_does_not_freeze_the_task_locally() {
        // Reproduces the reported failure: a binding mapped only to the three
        // states Jira's status categories can produce cannot express blocked,
        // review, or draft, and transitioning to one of them fails. The message
        // has to say which project and which state, because the original said
        // neither and cost a round trip to the operator to interpret.
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10009",
                project_key: "WWD",
                project_name: "WS: Website Development",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "10040".into(),
                        jira_status_name: "To Do".into(),
                        task_state: TaskState::Ready,
                    },
                    JiraStatusMapping {
                        jira_status_id: "10041".into(),
                        jira_status_name: "In Progress".into(),
                        task_state: TaskState::Active,
                    },
                ],
            )
            .unwrap();
        let task = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20009",
                    issue_key: "WWD-1",
                    summary: "Contribution new D/CW",
                    description: "",
                    status_id: "10040",
                    status_name: "To Do",
                    assignee_account_id: None,
                    assignee_name: None,
                    reporter_name: None,
                    remote_updated_at: "2026-08-18T12:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);

        // The local move succeeds. This used to fail with an error naming the
        // project and the state, which was an improvement on the message
        // before it — but it still meant one misconfigured Jira project could
        // stop thirteen tasks moving inside Swarm. The operator ruled on
        // 2026-08-22 that no external configuration error may do that.
        let blocked = store.transition_task(task.id, TaskState::Blocked).unwrap();
        assert_eq!(blocked.state, TaskState::Blocked);

        // The Jira write is queued rather than dropped, so nothing is silently
        // out of step: it fails where it can be seen and fixed.
        let queued: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM jira_transition_deliveries
                 WHERE task_id = ?1 AND state = 'queued'",
                [task.id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(queued, 1, "the write should be waiting, not discarded");

        // And an unmapped delivery does not take the batch with it. Returning
        // an error from the claim aborted every other queued transition too —
        // the same freeze one layer down.
        // available_at defaults to now, so the claim has to be made at a time
        // the row is actually eligible for.
        let now: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap();
        let claimed = store.claim_jira_transitions(now + 60).unwrap();
        assert!(
            claimed.is_empty(),
            "an unmapped transition is skipped, not dispatched"
        );
        let held: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM jira_transition_deliveries
                 WHERE task_id = ?1 AND state = 'conflict'
                   AND last_error = 'workflow_state_not_mapped'",
                [task.id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(held, 1, "the unmapped write should be a retryable conflict");

        // And it is retryable, so fixing the mapping in Settings is the whole
        // recovery rather than re-transitioning the task by hand.
        assert!(store.retry_jira_transition(task.id).unwrap());
    }

    use super::*;
    use swarm_domain::{ProviderKind, TaskActivityActor, TaskDetailsUpdate, TaskState};

    #[test]
    fn project_binding_is_idempotent_by_remote_project_id() {
        let store = TaskStore::in_memory().unwrap();
        let first = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10001",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        let refreshed = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10001",
                project_key: "SITE",
                project_name: "Web Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        assert_eq!(first.id, refreshed.id);
        assert_eq!(refreshed.project_key, "SITE");
        assert!(!refreshed.auto_sync_assigned);
        let enabled = store
            .set_jira_auto_sync_assigned(refreshed.id, true)
            .unwrap();
        assert!(enabled.auto_sync_assigned);
        assert_eq!(store.list_jira_project_bindings().unwrap().len(), 1);
    }

    #[test]
    fn workflow_mapping_is_complete_bounded_and_replaceable() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10002",
                project_key: "OPS",
                project_name: "Operations",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        assert!(!binding.workflow_mapped);
        let mappings = vec![
            JiraStatusMapping {
                jira_status_id: "1".into(),
                jira_status_name: "To Do".into(),
                task_state: TaskState::Ready,
            },
            JiraStatusMapping {
                jira_status_id: "3".into(),
                jira_status_name: "In Progress".into(),
                task_state: TaskState::Active,
            },
        ];
        let stored = store
            .replace_jira_status_mappings(binding.id, &mappings)
            .unwrap();
        assert_eq!(stored.len(), 2);
        assert!(stored.contains(&mappings[0]));
        assert!(stored.contains(&mappings[1]));
        assert!(
            store
                .get_jira_project_binding(binding.id)
                .unwrap()
                .workflow_mapped
        );
        assert!(matches!(
            store.replace_jira_status_mappings(binding.id, &[]),
            Err(TaskStoreError::InvalidJiraWorkflowMapping)
        ));
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn issue_sync_is_idempotent_and_preserves_swarm_owned_work() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Website",
                ProviderKind::ClaudeCode,
                "/projects/website",
                false,
                1,
            )
            .unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10001",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "1".into(),
                        jira_status_name: "To Do".into(),
                        task_state: TaskState::Ready,
                    },
                    JiraStatusMapping {
                        jira_status_id: "3".into(),
                        jira_status_name: "In Progress".into(),
                        task_state: TaskState::Active,
                    },
                ],
            )
            .unwrap();
        let first = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "Confirm every launch condition.",
                    status_id: "1",
                    status_name: "To Do",
                    assignee_account_id: Some("account-1"),
                    assignee_name: Some("Bea"),
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T12:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);
        assert_eq!(first.workspace, "jira://project/10001");
        assert_eq!(first.state, TaskState::Ready);
        assert_eq!(first.description, "Confirm every launch condition.");
        assert_eq!(first.assigned_worker_id, None);
        store
            .update_task_details(
                first.id,
                &TaskDetailsUpdate {
                    description: Some("Local execution notes".into()),
                    ..TaskDetailsUpdate::default()
                },
            )
            .unwrap();
        store.assign_task_to_worker(first.id, worker.id).unwrap();
        assert_eq!(
            store.get_task(first.id).unwrap().workspace,
            "/projects/website"
        );

        let refreshed = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the public launch page",
                    description: "Confirm desktop and mobile.",
                    status_id: "3",
                    status_name: "In Progress",
                    assignee_account_id: Some("account-1"),
                    assignee_name: Some("Bea"),
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T13:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);
        assert_eq!(refreshed.id, first.id);
        assert_eq!(refreshed.title, "Polish the public launch page");
        assert_eq!(refreshed.state, TaskState::Active);
        assert_eq!(refreshed.description, "Local execution notes");
        assert_eq!(refreshed.assigned_worker_id, Some(worker.id));
        assert_eq!(store.list_jira_issue_links(binding.id).unwrap().len(), 1);
        store
            .update_jira_issue_link_status(first.id, "4", "In Review")
            .unwrap();
        let transitioned_link = store.list_jira_issue_links(binding.id).unwrap().remove(0);
        assert_eq!(transitioned_link.jira_status_id, "4");
        assert_eq!(transitioned_link.jira_status_name, "In Review");

        let cursor = store
            .list_control_room_events(0)
            .unwrap()
            .events
            .last()
            .unwrap()
            .sequence;
        store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the public launch page",
                    description: "Confirm desktop and mobile.",
                    status_id: "3",
                    status_name: "In Progress",
                    assignee_account_id: Some("account-1"),
                    assignee_name: Some("Bea"),
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T13:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap();
        assert!(
            store
                .list_control_room_events(cursor)
                .unwrap()
                .events
                .is_empty(),
            "an unchanged Jira snapshot must not wake every connected client"
        );
    }

    /// The work is still started, so its ticket still says so, and whoever
    /// raised it is not told it went back to the queue for a five-minute
    /// reload (ADR 0270). A sync reads that status and must not take it for a
    /// start; a move somebody makes in Jira still counts.
    #[test]
    fn setting_work_aside_leaves_its_ticket_in_progress() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10004",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        let mapping = |id: &str, name: &str, task_state| JiraStatusMapping {
            jira_status_id: id.into(),
            jira_status_name: name.into(),
            task_state,
        };
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    mapping("1", "To Do", TaskState::Ready),
                    mapping("3", "In Progress", TaskState::Active),
                    mapping("4", "In Review", TaskState::Active),
                ],
            )
            .unwrap();
        let sync = |status_id: &str, status_name: &str| {
            store
                .sync_jira_issues(
                    binding.id,
                    &[JiraIssueSnapshot {
                        issue_id: "20009",
                        issue_key: "WEB-49",
                        summary: "Polish the launch page",
                        description: "Confirm every launch condition.",
                        status_id,
                        status_name,
                        assignee_account_id: None,
                        assignee_name: None,
                        reporter_name: None,
                        remote_updated_at: "2026-08-18T12:00:00.000+0000",
                        priority: TaskPriority::Normal,
                    }],
                )
                .unwrap()
                .remove(0)
        };
        let task = sync("3", "In Progress").id;

        store
            .transition_task_with_note(task, TaskState::Ready, "A reload goes first.")
            .unwrap();
        let writes: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM jira_transition_deliveries",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(writes, 0, "nothing is sent to the ticket");
        for _ in 0..2 {
            let synced = sync("3", "In Progress");
            assert_eq!(synced.state, TaskState::Ready);
            assert!(synced.set_aside.is_some());
        }

        assert_eq!(sync("4", "In Review").state, TaskState::Active);
    }

    /// No Jira status stands for merged work waiting to ship, or for work given
    /// up on, so the ticket stays where it is. Queueing one broke the queue's
    /// CHECK and took the task's own move down with it: on 2026-12-28 WWD-7209
    /// stayed in Review after its pull request merged. A sync then leaves the
    /// task alone until somebody moves the ticket.
    ///
    /// ABLATION: queue either state, or drop `held_here` from the sync, and
    /// this fails.
    #[test]
    fn a_state_jira_has_no_status_for_leaves_the_ticket_and_survives_a_sync() {
        for resting in [TaskState::AwaitingRelease, TaskState::Abandoned] {
            let store = TaskStore::in_memory().unwrap();
            let binding = website_project(&store);
            let mapping = |id: &str, name: &str, task_state| JiraStatusMapping {
                jira_status_id: id.into(),
                jira_status_name: name.into(),
                task_state,
            };
            store
                .replace_jira_status_mappings(
                    binding.id,
                    &[
                        mapping("3", "In Progress", TaskState::Active),
                        mapping("4", "In Review", TaskState::Review),
                        mapping("5", "Done", TaskState::Completed),
                    ],
                )
                .unwrap();
            let sync = |status_id: &str, status_name: &str| {
                store
                    .sync_jira_issues(
                        binding.id,
                        &[answer_endpoint_in(status_id, status_name, "Bring it back.")],
                    )
                    .unwrap()
                    .remove(0)
            };
            let task = sync("4", "In Review").id;

            store
                .transition_task_with_note(task, resting, "Merged.")
                .unwrap_or_else(|error| panic!("{resting}: {error}"));

            let writes: i64 = store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM jira_transition_deliveries",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(writes, 0, "{resting}: nothing is sent to the ticket");
            for _ in 0..2 {
                assert_eq!(sync("4", "In Review").state, resting);
            }
            // A move somebody makes in Jira still counts.
            assert_eq!(sync("5", "Done").state, TaskState::Completed);
        }
    }

    /// A hand-back takes its task out of Review as a set-aside, not a
    /// restart (ADR 0304), so its ticket is not sent back to the queue.
    #[test]
    fn a_hand_back_leaves_its_ticket_where_it_was() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10005",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "1".into(),
                        jira_status_name: "To Do".into(),
                        task_state: TaskState::Ready,
                    },
                    JiraStatusMapping {
                        jira_status_id: "3".into(),
                        jira_status_name: "In Progress".into(),
                        task_state: TaskState::Active,
                    },
                ],
            )
            .unwrap();
        let task = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20010",
                    issue_key: "WEB-50",
                    summary: "Proof the launch page",
                    description: "Every launch condition, read back.",
                    status_id: "3",
                    status_name: "In Progress",
                    assignee_account_id: None,
                    assignee_name: None,
                    reporter_name: None,
                    remote_updated_at: "2026-08-18T12:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0)
            .id;
        let worker = store
            .create_worker("Web", ProviderKind::ClaudeCode, "/workspace/web", false, 1)
            .unwrap();
        let session = swarm_domain::WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        store.assign_task(task, session).unwrap();
        if store.get_task(task).unwrap().state != TaskState::Active {
            store.transition_task(task, TaskState::Active).unwrap();
        }
        store.transition_task(task, TaskState::Review).unwrap();
        // A queued write is superseded by the next, so what counts is where
        // the ticket is sent, not how many writes there are.
        let sent_back = || -> i64 {
            store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM jira_transition_deliveries
                     WHERE task_id = ?1 AND target_task_state = 'ready'",
                    [task.to_string()],
                    |row| row.get(0),
                )
                .unwrap()
        };
        store
            .return_review_waiting_on(
                task,
                "Read the launch page back on staging.",
                &swarm_domain::HandBackWaits::new(Vec::new(), Vec::new()).unwrap(),
                &TaskActivityActor::operator(),
                1_000,
                None,
            )
            .unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Ready);
        assert_eq!(sent_back(), 0, "the ticket is not sent back to the queue");
    }

    #[test]
    // Keep removal, replay, and atomic rejection in one shared-store regression.
    #[allow(clippy::too_many_lines)]
    fn removed_jira_work_cannot_be_restored_as_a_local_task() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10003",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[JiraStatusMapping {
                    jira_status_id: "1".into(),
                    jira_status_name: "To Do".into(),
                    task_state: TaskState::Ready,
                }],
            )
            .unwrap();
        let task = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20003",
                    issue_key: "WEB-44",
                    summary: "Keep Jira authoritative",
                    description: "Do not restore this as local-only work.",
                    status_id: "1",
                    status_name: "To Do",
                    assignee_account_id: None,
                    assignee_name: None,
                    reporter_name: None,
                    remote_updated_at: "2026-08-18T12:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);

        store
            .remove_task_as(task.id, &TaskActivityActor::operator(), "")
            .unwrap();

        assert!(store.list_removed_local_tasks().unwrap().is_empty());
        assert!(matches!(
            store.restore_task_as(task.id, &TaskActivityActor::operator()),
            Err(TaskStoreError::JiraTaskCannotBeRestored)
        ));
        let removed = JiraIssueSnapshot {
            issue_id: "20003",
            issue_key: "WEB-44",
            summary: "Remote edit must not resurrect removed work",
            description: "Still assigned remotely",
            status_id: "1",
            status_name: "To Do",
            assignee_account_id: None,
            assignee_name: None,
            reporter_name: None,
            remote_updated_at: "2026-08-19T12:00:00.000+0000",
            priority: TaskPriority::Normal,
        };
        let available = JiraIssueSnapshot {
            issue_id: "20004",
            issue_key: "WEB-45",
            ..removed.clone()
        };
        for _ in 0..2 {
            let synced = store
                .sync_jira_issues(binding.id, &[removed.clone(), available.clone()])
                .unwrap();
            assert_eq!(synced.len(), 1);
            assert_ne!(synced[0].id, task.id);
            assert!(matches!(
                store.get_task(task.id),
                Err(TaskStoreError::NotFound)
            ));
            assert_eq!(store.list_jira_issue_links(binding.id).unwrap().len(), 2);
        }
        let removed_unmapped = JiraIssueSnapshot {
            status_id: "removed-status",
            status_name: "New remote workflow",
            ..removed
        };
        let synced = store
            .sync_jira_issues(binding.id, &[removed_unmapped, available.clone()])
            .unwrap();
        assert_eq!(synced.len(), 1);
        assert_eq!(synced[0].title, available.summary);
        assert!(matches!(
            store.get_task(task.id),
            Err(TaskStoreError::NotFound)
        ));

        // An unmapped retained issue still refuses atomically. Moving validation
        // inside the transaction must not leave an earlier new issue imported.
        let new_issue = JiraIssueSnapshot {
            issue_id: "20005",
            issue_key: "WEB-46",
            ..available.clone()
        };
        let retained_unmapped = JiraIssueSnapshot {
            status_id: "unknown",
            ..available
        };
        assert!(matches!(
            store.sync_jira_issues(binding.id, &[new_issue, retained_unmapped]),
            Err(TaskStoreError::InvalidJiraWorkflowMapping)
        ));
        assert_eq!(store.list_jira_issue_links(binding.id).unwrap().len(), 2);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn newer_remote_state_wins_over_a_pending_transition_and_can_reopen_work() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10001",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "1".into(),
                        jira_status_name: "To Do".into(),
                        task_state: TaskState::Ready,
                    },
                    JiraStatusMapping {
                        jira_status_id: "3".into(),
                        jira_status_name: "In Progress".into(),
                        task_state: TaskState::Active,
                    },
                    JiraStatusMapping {
                        jira_status_id: "5".into(),
                        jira_status_name: "Done".into(),
                        task_state: TaskState::Completed,
                    },
                ],
            )
            .unwrap();
        let task = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "",
                    status_id: "1",
                    status_name: "To Do",
                    assignee_account_id: Some("account-1"),
                    assignee_name: Some("Bea"),
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T12:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);

        store.transition_task(task.id, TaskState::Active).unwrap();
        let unchanged = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "",
                    status_id: "1",
                    status_name: "To Do",
                    assignee_account_id: Some("account-1"),
                    assignee_name: Some("Bea"),
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T12:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);
        assert_eq!(unchanged.state, TaskState::Active);
        assert_eq!(
            store
                .jira_transition_state_for_task(task.id)
                .unwrap()
                .as_deref(),
            Some("queued")
        );

        let closed = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "",
                    status_id: "5",
                    status_name: "Done",
                    assignee_account_id: Some("account-1"),
                    assignee_name: Some("Bea"),
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T12:05:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);
        assert_eq!(closed.state, TaskState::Completed);
        assert_eq!(
            store
                .jira_transition_state_for_task(task.id)
                .unwrap()
                .as_deref(),
            Some("conflict")
        );

        let reopened = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "",
                    status_id: "3",
                    status_name: "In Progress",
                    assignee_account_id: Some("account-1"),
                    assignee_name: Some("Bea"),
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T12:10:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);
        assert_eq!(reopened.state, TaskState::Active);
        assert_eq!(store.jira_transition_state_for_task(task.id).unwrap(), None);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn local_jira_transition_is_durable_bounded_and_acknowledged() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10001",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "1".into(),
                        jira_status_name: "To Do".into(),
                        task_state: TaskState::Ready,
                    },
                    JiraStatusMapping {
                        jira_status_id: "3".into(),
                        jira_status_name: "In Progress".into(),
                        task_state: TaskState::Active,
                    },
                ],
            )
            .unwrap();
        let task = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "",
                    status_id: "1",
                    status_name: "To Do",
                    assignee_account_id: None,
                    assignee_name: None,
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T12:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);

        let active = store.transition_task(task.id, TaskState::Active).unwrap();
        assert_eq!(active.state, TaskState::Active);
        assert_eq!(
            store
                .jira_transition_state_for_task(task.id)
                .unwrap()
                .as_deref(),
            Some("queued")
        );
        let now = 2_000_000_000;
        let dispatch = store.claim_jira_transitions(now).unwrap().remove(0);
        assert_eq!(dispatch.task_id, task.id);
        assert_eq!(dispatch.issue_key, "WEB-42");
        assert_eq!(dispatch.target_task_state, TaskState::Active);
        assert_eq!(dispatch.target_status_ids, vec!["3"]);
        assert!(
            store
                .fail_jira_transition(
                    &dispatch.id,
                    now,
                    JiraTransitionFailure::Retryable,
                    "network_unavailable",
                )
                .unwrap()
        );
        let stale_remote = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "",
                    status_id: "1",
                    status_name: "To Do",
                    assignee_account_id: None,
                    assignee_name: None,
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T12:01:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);
        assert_eq!(stale_remote.state, TaskState::Active);
        assert_eq!(
            store
                .jira_transition_state_for_task(task.id)
                .unwrap()
                .as_deref(),
            Some("queued")
        );
        assert!(store.claim_jira_transitions(now + 29).unwrap().is_empty());
        let retry = store.claim_jira_transitions(now + 30).unwrap().remove(0);
        assert_eq!(retry.id, dispatch.id);
        assert!(
            store
                .complete_jira_transition(&retry.id, "3", "In Progress", now + 31)
                .unwrap()
        );
        assert_eq!(store.jira_transition_state_for_task(task.id).unwrap(), None);
        let link = store.jira_issue_link_for_task(task.id).unwrap().unwrap();
        assert_eq!(link.jira_status_id, "3");
        assert_eq!(link.jira_status_name, "In Progress");

        let comment_id = store
            .queue_jira_comment(task.id, "Verified on desktop and mobile", false)
            .unwrap();
        assert_eq!(
            store
                .jira_comment_state_for_task(task.id)
                .unwrap()
                .as_deref(),
            Some("queued")
        );
        let comment = store.claim_jira_comments(now + 40).unwrap().remove(0);
        assert_eq!(comment.id, comment_id);
        assert_eq!(comment.issue_key, "WEB-42");
        assert_eq!(comment.body, "Verified on desktop and mobile");
        assert!(store.complete_jira_comment(&comment.id, now + 41).unwrap());
        assert_eq!(store.jira_comment_state_for_task(task.id).unwrap(), None);
    }

    #[test]
    fn crash_interrupted_jira_transition_becomes_explicitly_uncertain() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10001",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "1".into(),
                        jira_status_name: "To Do".into(),
                        task_state: TaskState::Ready,
                    },
                    JiraStatusMapping {
                        jira_status_id: "3".into(),
                        jira_status_name: "In Progress".into(),
                        task_state: TaskState::Active,
                    },
                ],
            )
            .unwrap();
        let task = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "",
                    status_id: "1",
                    status_name: "To Do",
                    assignee_account_id: None,
                    assignee_name: None,
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T12:00:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.claim_jira_transitions(2_000_000_000).unwrap();

        assert_eq!(store.recover_inflight_jira_transitions().unwrap(), 1);
        assert_eq!(
            store
                .jira_transition_state_for_task(task.id)
                .unwrap()
                .as_deref(),
            Some("uncertain")
        );
        assert!(store.claim_jira_transitions(1_000).unwrap().is_empty());
        assert!(store.retry_jira_transition(task.id).unwrap());
        let retried = store
            .claim_jira_transitions(2_000_000_000)
            .unwrap()
            .remove(0);
        assert!(
            store
                .fail_jira_transition(
                    &retried.id,
                    2_000_000_001,
                    JiraTransitionFailure::Uncertain,
                    "response_unknown",
                )
                .unwrap()
        );
        let acknowledged = store
            .sync_jira_issues(
                binding.id,
                &[JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "",
                    status_id: "3",
                    status_name: "In Progress",
                    assignee_account_id: None,
                    assignee_name: None,
                    reporter_name: None,
                    remote_updated_at: "2026-08-13T12:02:00.000+0000",
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0);
        assert_eq!(acknowledged.state, TaskState::Active);
        assert_eq!(store.jira_transition_state_for_task(task.id).unwrap(), None);
    }

    #[test]
    fn migrates_schema_v20_to_durable_jira_identity_and_mapping_tables() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hive.sqlite3");
        let store = TaskStore::open(&path).unwrap();
        drop(store);
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "DROP TABLE jira_issue_links;
                 DROP TABLE jira_status_mappings;
                 DROP TABLE jira_project_bindings;
                 PRAGMA user_version = 20;",
            )
            .unwrap();
        drop(connection);

        let migrated = TaskStore::open(&path).unwrap();
        assert!(migrated.list_jira_project_bindings().unwrap().is_empty());
        let version = migrated
            .connection()
            .unwrap()
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap();
        assert_eq!(version, crate::CURRENT_SCHEMA_VERSION);
    }

    /// A support project whose completed tickets resolve to "Resolved", with
    /// one imported ticket already handed to review.
    pub(crate) fn support_ticket_in_review(
        store: &TaskStore,
        confirm: bool,
    ) -> (JiraProjectBinding, Task) {
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10027",
                project_key: "IS",
                project_name: "IT: Support Requests",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "1".into(),
                        jira_status_name: "Open".into(),
                        task_state: TaskState::Ready,
                    },
                    JiraStatusMapping {
                        jira_status_id: "3".into(),
                        jira_status_name: "In Progress".into(),
                        task_state: TaskState::Active,
                    },
                    JiraStatusMapping {
                        jira_status_id: "5".into(),
                        jira_status_name: "Resolved".into(),
                        task_state: TaskState::Completed,
                    },
                ],
            )
            .unwrap();
        let binding = store
            .set_jira_confirm_resolution(binding.id, confirm)
            .unwrap();
        let task = store
            .sync_jira_issues(binding.id, &[support_snapshot("3", "In Progress")])
            .unwrap()
            .remove(0);
        store
            .transition_task_with_note(
                task.id,
                TaskState::Review,
                "Answered the requester's question.",
            )
            .unwrap();
        (binding, task)
    }

    pub(crate) fn support_snapshot<'a>(
        status_id: &'a str,
        status_name: &'a str,
    ) -> JiraIssueSnapshot<'a> {
        JiraIssueSnapshot {
            issue_id: "30736",
            issue_key: "IS-10736",
            summary: "Photo downloads are slow",
            description: "",
            status_id,
            status_name,
            assignee_account_id: None,
            assignee_name: None,
            reporter_name: Some("  Dana Reyes "),
            remote_updated_at: "2026-10-22T12:00:00.000+0000",
            priority: TaskPriority::Normal,
        }
    }

    /// The sweep's own completion, as IS-10736 was closed: an empty commit
    /// report on reviewed work.
    pub(crate) fn settle_as_the_coordinator(store: &TaskStore, task: &Task) {
        store
            .record_task_commits(
                task.id,
                &task.workspace,
                swarm_domain::CommitRepositoryState::Read,
                &[],
                1_000,
            )
            .unwrap();
        let settled = store
            .settle_reviewed_work_without_deployment_page(1_001, None)
            .unwrap()
            .closed;
        assert_eq!(
            settled,
            vec![task.id],
            "the sweep closes the task here as before"
        );
    }

    /// ⚠️ THE BUG, ON A PROJECT THAT ASKS. IS-10736 and IS-10688 were resolved in
    /// Jira by the coordinator's no-commits sweep with no reply posted, and the
    /// requester reopened both. The operator chose to confirm each Resolved
    /// (decision 01a1690b). The task still completes; the Jira write waits.
    #[test]
    fn a_completion_the_operator_did_not_make_waits_for_them_on_a_project_that_asks() {
        let store = TaskStore::in_memory().unwrap();
        let (_, task) = support_ticket_in_review(&store, true);

        settle_as_the_coordinator(&store, &task);

        assert_eq!(store.get_task(task.id).unwrap().state, TaskState::Completed);
        assert_eq!(
            store
                .jira_transition_state_for_task(task.id)
                .unwrap()
                .as_deref(),
            Some("held")
        );
        assert!(
            store
                .claim_jira_transitions(2_000_000_000)
                .unwrap()
                .is_empty(),
            "nothing may reach Jira before the operator confirms"
        );
        let held = store.held_jira_resolutions().unwrap();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].issue_key, "IS-10736");
        assert_eq!(held[0].last_reply_at, None, "no comment was ever posted");
        assert_eq!(
            held[0].handoff.as_deref(),
            Some("Answered the requester's question.")
        );
    }

    /// ADR 0361. The card that asks to resolve a ticket shows the last reply on
    /// it. A note the requester never saw is not one.
    #[test]
    fn a_staff_only_note_is_kept_as_one_and_is_no_reply() {
        let store = TaskStore::in_memory().unwrap();
        let (_, task) = support_ticket_in_review(&store, true);
        store
            .queue_jira_comment(task.id, "The account was locked.", true)
            .unwrap();
        let note = store.claim_jira_comments(2_000_000_000).unwrap().remove(0);
        assert!(note.staff_only);
        assert!(
            store
                .complete_jira_comment(&note.id, 2_000_000_001)
                .unwrap()
        );

        settle_as_the_coordinator(&store, &task);

        let held = store.held_jira_resolutions().unwrap().remove(0);
        assert_eq!((held.last_reply_at, held.last_reply), (None, None));
    }

    /// Queen completing it is held too: she approves the no-deployment claim
    /// as before, and that does not answer whether to resolve the ticket.
    #[test]
    fn queens_completion_is_held_as_well() {
        let store = TaskStore::in_memory().unwrap();
        let (_, task) = support_ticket_in_review(&store, true);
        let queen = TaskActivityActor {
            kind: TaskActivityActorKind::Worker,
            id: Some("queen".into()),
        };

        store
            .transition_task_with_note_as(task.id, TaskState::Completed, "Approved.", &queen)
            .unwrap();

        assert_eq!(
            store
                .jira_transition_state_for_task(task.id)
                .unwrap()
                .as_deref(),
            Some("held")
        );
    }

    /// The operator completing a task is the confirmation, so it never waits
    /// on themselves.
    #[test]
    fn the_operators_own_completion_resolves_the_ticket_straight_away() {
        let store = TaskStore::in_memory().unwrap();
        let (_, task) = support_ticket_in_review(&store, true);

        store
            .transition_task_with_note_as(
                task.id,
                TaskState::Completed,
                "",
                &TaskActivityActor::operator(),
            )
            .unwrap();

        let dispatch = store
            .claim_jira_transitions(2_000_000_000)
            .unwrap()
            .remove(0);
        assert_eq!(dispatch.target_task_state, TaskState::Completed);
        assert_eq!(dispatch.target_status_ids, vec!["5"]);
        assert!(store.held_jira_resolutions().unwrap().is_empty());
    }

    /// A project that does not ask, such as website development, resolves
    /// exactly as it did before.
    #[test]
    fn a_project_that_does_not_ask_resolves_as_before() {
        let store = TaskStore::in_memory().unwrap();
        let (_, task) = support_ticket_in_review(&store, false);

        settle_as_the_coordinator(&store, &task);

        let dispatch = store
            .claim_jira_transitions(2_000_000_000)
            .unwrap()
            .remove(0);
        assert_eq!(dispatch.target_task_state, TaskState::Completed);
        assert!(store.held_jira_resolutions().unwrap().is_empty());
    }

    /// Confirming releases the write to the ordinary sender; leaving it open
    /// drops it and the task stays completed. Either answer settles it once.
    #[test]
    fn confirming_sends_the_resolution_and_leaving_it_open_drops_it() {
        let store = TaskStore::in_memory().unwrap();
        let (_, task) = support_ticket_in_review(&store, true);
        settle_as_the_coordinator(&store, &task);

        assert!(store.confirm_jira_resolution(task.id).unwrap());
        assert!(
            !store.confirm_jira_resolution(task.id).unwrap(),
            "a second press changes nothing"
        );
        let dispatch = store
            .claim_jira_transitions(2_000_000_000)
            .unwrap()
            .remove(0);
        assert_eq!(dispatch.issue_key, "IS-10736");
        assert_eq!(dispatch.target_status_ids, vec!["5"]);
        assert!(store.held_jira_resolutions().unwrap().is_empty());

        let other = TaskStore::in_memory().unwrap();
        let (other_binding, open) = support_ticket_in_review(&other, true);
        settle_as_the_coordinator(&other, &open);
        assert!(other.leave_jira_ticket_open(open.id).unwrap());
        assert!(
            other
                .claim_jira_transitions(2_000_000_000)
                .unwrap()
                .is_empty()
        );
        assert!(other.held_jira_resolutions().unwrap().is_empty());
        assert_eq!(other.get_task(open.id).unwrap().state, TaskState::Completed);
        assert_eq!(
            other
                .jira_transition_state_for_task(open.id)
                .unwrap()
                .as_deref(),
            Some("declined")
        );
        // Jira still reads "In Progress", and a sync must not reopen the task.
        let synced = other
            .sync_jira_issues(other_binding.id, &[support_snapshot("3", "In Progress")])
            .unwrap()
            .remove(0);
        assert_eq!(synced.state, TaskState::Completed);
    }

    /// ⚠️ A SYNC MUST NOT REOPEN A HELD COMPLETION. Jira still says "In
    /// Progress" while the resolution waits, and the sync treats Jira as the
    /// truth whenever no write is outstanding. Held is outstanding.
    #[test]
    fn a_sync_leaves_a_held_completion_alone_until_jira_moves_the_ticket() {
        let store = TaskStore::in_memory().unwrap();
        let (binding, task) = support_ticket_in_review(&store, true);
        settle_as_the_coordinator(&store, &task);

        let unchanged = store
            .sync_jira_issues(binding.id, &[support_snapshot("3", "In Progress")])
            .unwrap()
            .remove(0);
        assert_eq!(unchanged.state, TaskState::Completed);
        assert_eq!(store.held_jira_resolutions().unwrap().len(), 1);

        // Someone resolves it by hand: the write is already made.
        let resolved = store
            .sync_jira_issues(binding.id, &[support_snapshot("5", "Resolved")])
            .unwrap()
            .remove(0);
        assert_eq!(resolved.state, TaskState::Completed);
        assert!(store.held_jira_resolutions().unwrap().is_empty());
        assert_eq!(store.jira_transition_state_for_task(task.id).unwrap(), None);
    }

    /// Replacing a queued write with a newer state keeps its backoff. Only a
    /// confirmed hold is made available at once; a write that failed on the
    /// network still waits before it is tried again.
    #[test]
    fn a_superseded_write_keeps_its_backoff() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10001",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "1".into(),
                        jira_status_name: "To Do".into(),
                        task_state: TaskState::Ready,
                    },
                    JiraStatusMapping {
                        jira_status_id: "3".into(),
                        jira_status_name: "In Progress".into(),
                        task_state: TaskState::Active,
                    },
                    JiraStatusMapping {
                        jira_status_id: "5".into(),
                        jira_status_name: "Done".into(),
                        task_state: TaskState::Completed,
                    },
                ],
            )
            .unwrap();
        let task = store
            .sync_jira_issues(binding.id, &[support_snapshot("1", "To Do")])
            .unwrap()
            .remove(0);
        store.transition_task(task.id, TaskState::Active).unwrap();
        let now = 2_000_000_000;
        let dispatch = store.claim_jira_transitions(now).unwrap().remove(0);
        assert!(
            store
                .fail_jira_transition(
                    &dispatch.id,
                    now,
                    JiraTransitionFailure::Retryable,
                    "network_unavailable",
                )
                .unwrap()
        );

        store.transition_task(task.id, TaskState::Review).unwrap();
        store
            .transition_task_with_note_as(
                task.id,
                TaskState::Completed,
                "",
                &TaskActivityActor::operator(),
            )
            .unwrap();

        assert!(store.claim_jira_transitions(now + 29).unwrap().is_empty());
        let retry = store.claim_jira_transitions(now + 30).unwrap().remove(0);
        assert_eq!(retry.target_task_state, TaskState::Completed);
    }

    /// Jira moving the ticket anywhere else makes the held write stale, as a
    /// sent write would be, and the card goes.
    #[test]
    fn jira_reopening_a_held_ticket_ends_the_hold() {
        let store = TaskStore::in_memory().unwrap();
        let (binding, task) = support_ticket_in_review(&store, true);
        settle_as_the_coordinator(&store, &task);

        let reopened = store
            .sync_jira_issues(binding.id, &[support_snapshot("1", "Open")])
            .unwrap()
            .remove(0);

        assert_eq!(reopened.state, TaskState::Ready);
        assert!(store.held_jira_resolutions().unwrap().is_empty());
        assert!(
            store
                .claim_jira_transitions(2_000_000_000)
                .unwrap()
                .is_empty()
        );
    }

    /// One WWD project mapped To Do -> Ready, for the description tests.
    fn website_project(store: &TaskStore) -> JiraProjectBinding {
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10009",
                project_key: "WWD",
                project_name: "WS: Website Development",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[JiraStatusMapping {
                    jira_status_id: "10040".into(),
                    jira_status_name: "To Do".into(),
                    task_state: TaskState::Ready,
                }],
            )
            .unwrap();
        binding
    }

    fn answer_endpoint(description: &str) -> JiraIssueSnapshot<'_> {
        JiraIssueSnapshot {
            issue_id: "27053",
            issue_key: "WWD-7053",
            summary: "AI search answer endpoint",
            description,
            status_id: "10040",
            status_name: "To Do",
            assignee_account_id: None,
            assignee_name: None,
            reporter_name: None,
            remote_updated_at: "2026-10-30T13:00:00.000+0000",
            priority: TaskPriority::Normal,
        }
    }

    fn jira_notes(store: &TaskStore, task: TaskId) -> Vec<String> {
        store
            .list_task_activity(task, 50)
            .unwrap()
            .events
            .into_iter()
            .filter(|event| {
                event.actor_kind == TaskActivityActorKind::Jira
                    && event.kind == swarm_domain::TaskActivityKind::DetailsUpdated
            })
            .map(|event| event.note)
            .collect()
    }

    /// ADR 0133, and the case the task was filed on: WWD-7053 was rewritten in
    /// Jira three times in one day while its board copy kept the import text.
    /// Nobody had taken it, so the board copy should simply follow Jira.
    #[test]
    fn an_unrouted_task_takes_a_description_edited_in_jira() {
        let store = TaskStore::in_memory().unwrap();
        let binding = website_project(&store);
        let task = store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint("Merge and deploy are operator decisions.")],
            )
            .unwrap()
            .remove(0);

        let refreshed = store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint("Queen may release once checks pass.")],
            )
            .unwrap()
            .remove(0);

        assert_eq!(refreshed.description, "Queen may release once checks pass.");
        assert_eq!(
            jira_notes(&store, task.id),
            ["Description refreshed from Jira WWD-7053"]
        );
        assert!(
            store
                .unapplied_jira_descriptions(&[task.id])
                .unwrap()
                .is_empty(),
            "an applied change has nothing left to list beside the task"
        );

        // The same text again is not another edit.
        let cursor = store
            .list_control_room_events(0)
            .unwrap()
            .events
            .last()
            .unwrap()
            .sequence;
        store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint("Queen may release once checks pass.")],
            )
            .unwrap();
        assert_eq!(jira_notes(&store, task.id).len(), 1);
        assert!(
            store
                .list_control_room_events(cursor)
                .unwrap()
                .events
                .is_empty()
        );
    }

    /// ⚠️ THE GUARD ON THE FIX. A description governs what the work is for, so
    /// Jira rewriting it must not change the job under the worker doing it.
    /// The worker is told instead, with Jira's text beside its own, and the
    /// text is applied once nobody holds the task.
    #[test]
    fn a_task_somebody_holds_keeps_its_description_and_lists_jiras_beside_it() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Website",
                ProviderKind::ClaudeCode,
                "/projects/website",
                false,
                1,
            )
            .unwrap();
        let binding = website_project(&store);
        let task = store
            .sync_jira_issues(binding.id, &[answer_endpoint("Build the answer endpoint.")])
            .unwrap()
            .remove(0);
        store.assign_task_to_worker(task.id, worker.id).unwrap();

        let kept = store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint("Build it behind an off switch.")],
            )
            .unwrap()
            .remove(0);

        assert_eq!(kept.description, "Build the answer endpoint.");
        let listed = store.unapplied_jira_descriptions(&[task.id]).unwrap();
        let change = listed
            .get(&task.id)
            .expect("Jira's text is listed beside the task");
        assert_eq!(change.issue_key, "WWD-7053");
        assert_eq!(change.description, "Build it behind an off switch.");
        assert_eq!(jira_notes(&store, task.id).len(), 1);

        // Reading the same edit again records nothing new.
        store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint("Build it behind an off switch.")],
            )
            .unwrap();
        assert_eq!(jira_notes(&store, task.id).len(), 1);

        // Unrouted, it takes the text it was kept from without another edit.
        store.unassign_task(task.id).unwrap();
        let applied = store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint("Build it behind an off switch.")],
            )
            .unwrap()
            .remove(0);
        assert_eq!(applied.description, "Build it behind an off switch.");
        assert!(
            store
                .unapplied_jira_descriptions(&[task.id])
                .unwrap()
                .is_empty()
        );
    }

    /// The same rule as priority: an edit made on this board is somebody's
    /// judgement, and an unchanged Jira issue re-sent every few minutes must not
    /// undo it. Only a new edit in Jira replaces it.
    #[test]
    fn a_description_edited_here_survives_until_jira_is_edited_again() {
        let store = TaskStore::in_memory().unwrap();
        let binding = website_project(&store);
        let task = store
            .sync_jira_issues(binding.id, &[answer_endpoint("From Jira.")])
            .unwrap()
            .remove(0);
        store
            .update_task_details(
                task.id,
                &TaskDetailsUpdate {
                    description: Some("Clarified on the board.".into()),
                    ..TaskDetailsUpdate::default()
                },
            )
            .unwrap();

        let resent = store
            .sync_jira_issues(binding.id, &[answer_endpoint("From Jira.")])
            .unwrap()
            .remove(0);
        assert_eq!(resent.description, "Clarified on the board.");

        let edited = store
            .sync_jira_issues(binding.id, &[answer_endpoint("Edited in Jira.")])
            .unwrap()
            .remove(0);
        assert_eq!(edited.description, "Edited in Jira.");
    }

    /// A Hive upgrading to schema 217 already holds the stale copies, and the
    /// upgrade has to catch them: the column is backfilled with each task's own
    /// description, so the first sync afterwards sees Jira's text as an edit.
    #[test]
    fn an_upgraded_hive_refreshes_a_description_jira_edited_before_the_upgrade() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hive.db");
        let store = TaskStore::open(&path).unwrap();
        let binding = website_project(&store);
        let task = store
            .sync_jira_issues(binding.id, &[answer_endpoint("Import-time brief.")])
            .unwrap()
            .remove(0);
        store
            .connection()
            .unwrap()
            .execute_batch(
                "ALTER TABLE jira_issue_links DROP COLUMN jira_description_unapplied_at;
                 ALTER TABLE jira_issue_links DROP COLUMN jira_description;
                 PRAGMA user_version = 216;",
            )
            .unwrap();
        drop(store);

        let store = TaskStore::open(&path).unwrap();
        let backfilled: Option<String> = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT jira_description FROM jira_issue_links WHERE task_id = ?1",
                [task.id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(backfilled.as_deref(), Some("Import-time brief."));

        let refreshed = store
            .sync_jira_issues(binding.id, &[answer_endpoint("Rewritten in Jira.")])
            .unwrap()
            .remove(0);
        assert_eq!(refreshed.description, "Rewritten in Jira.");
        store.verify_integrity().unwrap();
    }

    /// The same project with its backlog and done statuses mapped too.
    fn website_project_with_backlog_and_done(store: &TaskStore) -> JiraProjectBinding {
        let binding = website_project(store);
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "10000".into(),
                        jira_status_name: "Backlog".into(),
                        task_state: TaskState::Draft,
                    },
                    JiraStatusMapping {
                        jira_status_id: "10040".into(),
                        jira_status_name: "To Do".into(),
                        task_state: TaskState::Ready,
                    },
                    JiraStatusMapping {
                        jira_status_id: "10041".into(),
                        jira_status_name: "Done".into(),
                        task_state: TaskState::Completed,
                    },
                ],
            )
            .unwrap();
        binding
    }

    fn answer_endpoint_in<'a>(
        status_id: &'a str,
        status_name: &'a str,
        description: &'a str,
    ) -> JiraIssueSnapshot<'a> {
        JiraIssueSnapshot {
            status_id,
            status_name,
            ..answer_endpoint(description)
        }
    }

    /// Jira's backlog maps to Draft, and a Draft nobody holds is as unrouted
    /// as a Ready one: nobody is building to its brief yet.
    #[test]
    fn a_draft_nobody_holds_takes_a_description_edited_in_jira() {
        let store = TaskStore::in_memory().unwrap();
        let binding = website_project_with_backlog_and_done(&store);
        let task = store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint_in("10000", "Backlog", "Rough idea.")],
            )
            .unwrap()
            .remove(0);
        assert_eq!(task.state, TaskState::Draft);

        let refreshed = store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint_in("10000", "Backlog", "Refined idea.")],
            )
            .unwrap()
            .remove(0);
        assert_eq!(refreshed.description, "Refined idea.");
    }

    /// A Jira status can move a draft straight to Blocked, outside the
    /// lifecycle. That is not a draft Queen blocked behind unfinished work
    /// (ADR 0152), so answering a decision it waits on still asks the operator
    /// to release it, as it did before.
    #[test]
    fn a_draft_jira_blocks_is_still_released_by_the_operator() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "90001",
                project_key: "FIX",
                project_name: "Fixture project",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    JiraStatusMapping {
                        jira_status_id: "1".into(),
                        jira_status_name: "Backlog".into(),
                        task_state: TaskState::Draft,
                    },
                    JiraStatusMapping {
                        jira_status_id: "2".into(),
                        jira_status_name: "On hold".into(),
                        task_state: TaskState::Blocked,
                    },
                ],
            )
            .unwrap();
        let issue = |status_id: &'static str,
                     status_name: &'static str,
                     remote_updated_at: &'static str| JiraIssueSnapshot {
            issue_id: "90002",
            issue_key: "FIX-1",
            summary: "Fixture follow-up",
            description: "",
            status_id,
            status_name,
            assignee_account_id: None,
            assignee_name: None,
            reporter_name: None,
            remote_updated_at,
            priority: TaskPriority::Normal,
        };
        let task = store
            .sync_jira_issues(
                binding.id,
                &[issue("1", "Backlog", "2026-11-01T12:00:00.000+0000")],
            )
            .unwrap()
            .remove(0);
        assert_eq!(task.state, TaskState::Draft);
        let decision = store
            .create_decision_request(&crate::NewDecisionRequest {
                requesting_worker_id: queen.id,
                task_id: Some(task.id),
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Choose the scope",
                summary: "Fixture.",
                reason: "Fixture.",
                risk: "",
                evidence: "",
                suggested_action: "Proceed",
                allowed_actions: &["Proceed".to_owned()],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        let held = store
            .sync_jira_issues(
                binding.id,
                &[issue("2", "On hold", "2026-11-01T13:00:00.000+0000")],
            )
            .unwrap()
            .remove(0);
        assert_eq!(held.state, TaskState::Blocked);

        store
            .resolve_decision_request(decision.id, "Proceed", "", "test")
            .unwrap();
        assert_eq!(
            store.work_left_parked_by(decision.id).unwrap(),
            vec![crate::LeftParked {
                task: task.id,
                comes_back: false
            }],
            "a block Jira made names no wait, so nothing but this brings it back"
        );
    }

    /// Closed work keeps the description it was closed against, because that
    /// is the record of what was done. If Jira reopens it to nobody, the text
    /// Jira was edited to meanwhile is what the next worker needs.
    #[test]
    fn a_closed_task_keeps_its_description_until_jira_reopens_it() {
        let store = TaskStore::in_memory().unwrap();
        let binding = website_project_with_backlog_and_done(&store);
        let task = store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint_in("10040", "To Do", "First brief.")],
            )
            .unwrap()
            .remove(0);

        let closed = store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint_in("10041", "Done", "Second brief.")],
            )
            .unwrap()
            .remove(0);
        assert_eq!(closed.state, TaskState::Completed);
        assert_eq!(closed.description, "First brief.");

        let reopened = store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint_in("10040", "To Do", "Second brief.")],
            )
            .unwrap()
            .remove(0);
        assert_eq!(reopened.state, TaskState::Ready);
        assert_eq!(reopened.description, "Second brief.");
        assert!(
            store
                .unapplied_jira_descriptions(&[task.id])
                .unwrap()
                .is_empty()
        );
    }

    /// Bringing the brief into line with Jira by hand settles the change at
    /// once, so the worker is not told about a difference that is gone.
    #[test]
    fn matching_the_description_to_jira_settles_a_kept_change() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Website",
                ProviderKind::ClaudeCode,
                "/projects/website",
                false,
                1,
            )
            .unwrap();
        let binding = website_project(&store);
        let task = store
            .sync_jira_issues(binding.id, &[answer_endpoint("Build the answer endpoint.")])
            .unwrap()
            .remove(0);
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store
            .sync_jira_issues(
                binding.id,
                &[answer_endpoint("Build it behind an off switch.")],
            )
            .unwrap();
        assert_eq!(
            store.unapplied_jira_descriptions(&[task.id]).unwrap().len(),
            1
        );

        store
            .update_task_details(
                task.id,
                &TaskDetailsUpdate {
                    description: Some("Build it behind an off switch.".into()),
                    ..TaskDetailsUpdate::default()
                },
            )
            .unwrap();

        assert!(
            store
                .unapplied_jira_descriptions(&[task.id])
                .unwrap()
                .is_empty()
        );
    }
}
