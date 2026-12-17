use std::str::FromStr;

use rusqlite::{OptionalExtension, params};
use swarm_domain::{
    ApiaryId, ApiaryPrerequisiteStatus, ApiaryTask, ApiaryTaskEvent, ApiaryTaskId,
    ApiaryTaskSource, ApiaryTaskWait, FEDERATION_PROTOCOL_VERSION,
    FEDERATION_TASK_FEED_SCHEMA_VERSION, FederationNodeId, FederationTaskCommand,
    FederationTaskCommandId, FederationTaskCommandKind, FederationTaskCommandOutcome,
    FederationTaskCommandReceipt, FederationTaskOutboxEntry, FederationTaskOutboxState,
    FederationTaskOutboxStatus, FederationTaskPage, FederationTaskSyncStatus, HiveId,
    LocalApiaryContext, LocalApiaryRole, LocalApiaryTaskExecution, OrphanCause,
    PrerequisiteStanding, TaskActivityActorKind, TaskId, TaskPriority, TaskState, WorkerId,
    blocked_by,
};

use crate::{
    ControlRoomEventKind, MAX_TASK_DESCRIPTION_BYTES, MAX_TASK_TITLE_BYTES, TaskStore,
    TaskStoreError,
    federation::{authenticate_member_credential, decode_node_credential},
    insert_control_room_event, parse_domain_id,
};

const MAX_FEDERATION_TASK_PAGE: usize = 100;
pub(crate) const MAX_APIARY_TASKS: usize = 10_000;
const MAX_APIARY_TASK_COMMANDS: usize = 10_000;
const MAX_LOCAL_TASK_OUTBOX: usize = 1_024;
pub const MAX_FEDERATION_TASK_COMMAND_BATCH: usize = 20;

impl TaskStore {
    /// Creates one Keeper-canonical Swarm task and appends its first ordered
    /// federation event atomically. Jira is not read or mutated.
    ///
    /// # Errors
    /// Rejects non-Keepers, invalid or over-capacity content, and persistence failures.
    pub fn create_apiary_task(
        &self,
        title: &str,
        description: &str,
        priority: TaskPriority,
        now: i64,
    ) -> Result<ApiaryTask, TaskStoreError> {
        self.create_apiary_task_for_hive(title, description, priority, None, now)
    }

    /// Creates one Keeper-canonical Swarm task, optionally routing its durable
    /// home to one active Member Hive. The Keeper never selects a private
    /// worker, repository, terminal, or provider session.
    ///
    /// # Errors
    /// Rejects non-Keepers, unknown or departed target Hives, invalid content,
    /// capacity exhaustion, and persistence failures.
    pub fn create_apiary_task_for_hive(
        &self,
        title: &str,
        description: &str,
        priority: TaskPriority,
        home_hive_id: Option<HiveId>,
        now: i64,
    ) -> Result<ApiaryTask, TaskStoreError> {
        let title = title.trim();
        if title.is_empty()
            || title.len() > MAX_TASK_TITLE_BYTES
            || description.len() > MAX_TASK_DESCRIPTION_BYTES
            || now < 0
        {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let identity = self.local_hive_identity()?;
        let LocalApiaryContext::Federated { apiary, local_role } = self.local_apiary_context()?
        else {
            return Err(TaskStoreError::ApiaryKeeperRequired);
        };
        if local_role != LocalApiaryRole::Keeper
            || apiary.keeper_operator_id != identity.operator.id
        {
            return Err(TaskStoreError::ApiaryKeeperRequired);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let task = insert_apiary_task_for_hive(
            &transaction,
            apiary.id,
            NewApiaryTask {
                title,
                description,
                priority,
                state: TaskState::Ready,
                wait: None,
            },
            home_hive_id,
            now,
        )?;
        transaction.commit()?;
        Ok(task)
    }

    /// Returns one bounded ordered page to the exact authenticated member.
    /// The feed contains Swarm tasks only and never Jira issue content.
    ///
    /// # Errors
    /// Rejects invalid credentials/cursors, non-Keepers, corrupt records, and storage failures.
    pub fn federation_task_page(
        &self,
        node_credential: &str,
        after: i64,
        now: i64,
    ) -> Result<FederationTaskPage, TaskStoreError> {
        if after < 0 || now < 0 {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let credential = decode_node_credential(node_credential)?;
        let identity = self.local_hive_identity()?;
        let connection = self.connection()?;
        let member = authenticate_member_credential(&connection, &identity, &credential, now)?;
        let mut statement = connection.prepare(
            "SELECT sequence, snapshot_json FROM apiary_task_events
             WHERE apiary_id = ?1 AND sequence > ?2
             ORDER BY sequence ASC LIMIT ?3",
        )?;
        let rows = statement.query_map(
            params![
                member.apiary.to_string(),
                after,
                MAX_FEDERATION_TASK_PAGE + 1
            ],
            apiary_task_event_from_row,
        )?;
        let mut events = rows.collect::<Result<Vec<_>, _>>()?;
        let has_more = events.len() > MAX_FEDERATION_TASK_PAGE;
        events.truncate(MAX_FEDERATION_TASK_PAGE);
        let next_cursor = events.last().map_or(after, |event| event.sequence);
        Ok(FederationTaskPage {
            schema_version: FEDERATION_TASK_FEED_SCHEMA_VERSION,
            protocol_version: FEDERATION_PROTOCOL_VERSION,
            apiary_id: member.apiary,
            member_node_id: member.node,
            events,
            next_cursor,
            has_more,
            generated_at: now,
            accepts_wait_updates: true,
        })
    }

    /// Atomically applies one Keeper page to the member projection and advances
    /// its durable cursor. Exact retries are harmless; gaps fail closed.
    ///
    /// # Errors
    /// Rejects non-Members, foreign, malformed, oversized, or gapped pages and storage failures.
    pub fn apply_federation_task_page(
        &self,
        page: &FederationTaskPage,
        now: i64,
    ) -> Result<FederationTaskSyncStatus, TaskStoreError> {
        self.require_local_federation_member()?;
        if page.schema_version != FEDERATION_TASK_FEED_SCHEMA_VERSION
            || page.protocol_version != FEDERATION_PROTOCOL_VERSION
            || page.next_cursor < 0
            || page.generated_at < 0
            || now < 0
            || page.events.len() > MAX_FEDERATION_TASK_PAGE
        {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let LocalApiaryContext::Federated { apiary, local_role } = self.local_apiary_context()?
        else {
            return Err(TaskStoreError::InvalidFederationTask);
        };
        if local_role != LocalApiaryRole::Member || apiary.id != page.apiary_id {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let connection = self.connection()?;
        let receipt_json = connection.query_row(
            "SELECT receipt_json FROM local_federation_membership WHERE singleton = 1",
            [],
            |row| row.get::<_, String>(0),
        )?;
        let receipt: swarm_domain::FederationMembershipReceipt =
            serde_json::from_str(&receipt_json)
                .map_err(|_| TaskStoreError::InvalidFederationTask)?;
        if receipt.payload.member_node_id != page.member_node_id {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        drop(connection);

        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let prior_cursor = transaction
            .query_row(
                "SELECT cursor FROM local_apiary_task_sync WHERE singleton = 1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0);
        // Every page says it, events or not, so a Keeper that updates is heard
        // on the next poll rather than at its next change.
        record_keeper_accepts_wait_updates(&transaction, prior_cursor, page.accepts_wait_updates)?;
        if page.next_cursor <= prior_cursor {
            transaction.commit()?;
            drop(connection);
            return self.federation_task_sync_status();
        }
        let first_new = page
            .events
            .iter()
            .find(|event| event.sequence > prior_cursor)
            .ok_or(TaskStoreError::InvalidFederationTask)?;
        if first_new.sequence != prior_cursor.saturating_add(1)
            || page.events.last().map(|event| event.sequence) != Some(page.next_cursor)
            || page
                .events
                .windows(2)
                .any(|pair| pair[1].sequence != pair[0].sequence + 1)
        {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        for event in page
            .events
            .iter()
            .filter(|event| event.sequence > prior_cursor)
        {
            validate_apiary_task(&event.task, page.apiary_id)?;
            let serialized = serde_json::to_string(&event.task)
                .map_err(|_| TaskStoreError::InvalidFederationTask)?;
            transaction.execute(
                "INSERT INTO local_apiary_tasks
                    (task_id, apiary_id, revision, snapshot_json, last_event_sequence, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(task_id) DO UPDATE SET
                    revision = excluded.revision,
                    snapshot_json = excluded.snapshot_json,
                    last_event_sequence = excluded.last_event_sequence,
                    updated_at = excluded.updated_at
                 WHERE excluded.revision >= local_apiary_tasks.revision",
                params![
                    event.task.id.to_string(),
                    event.task.apiary_id.to_string(),
                    event.task.revision,
                    serialized,
                    event.sequence,
                    now,
                ],
            )?;
        }
        transaction.execute(
            "INSERT INTO local_apiary_task_sync (singleton, cursor, last_applied_at)
             VALUES (1, ?1, ?2)
             ON CONFLICT(singleton) DO UPDATE SET
                cursor = excluded.cursor, last_applied_at = excluded.last_applied_at",
            params![page.next_cursor, now],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        drop(connection);
        self.federation_task_sync_status()
    }

    /// Returns content-free durable member projection evidence.
    ///
    /// # Errors
    /// Returns an error when projection state is corrupt or unavailable.
    pub fn federation_task_sync_status(&self) -> Result<FederationTaskSyncStatus, TaskStoreError> {
        let connection = self.connection()?;
        let (cursor, last_applied_at) = connection
            .query_row(
                "SELECT cursor, last_applied_at FROM local_apiary_task_sync WHERE singleton = 1",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
            )
            .optional()?
            .unwrap_or((0, None));
        let task_count =
            connection.query_row("SELECT COUNT(*) FROM local_apiary_tasks", [], |row| {
                row.get::<_, usize>(0)
            })?;
        Ok(FederationTaskSyncStatus {
            cursor,
            task_count,
            last_applied_at,
        })
    }

    /// Lists the last verified member-local task snapshots.
    ///
    /// # Errors
    /// Returns an error when a snapshot is corrupt or storage is unavailable.
    pub fn list_local_apiary_tasks(&self) -> Result<Vec<ApiaryTask>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT snapshot_json FROM local_apiary_tasks ORDER BY updated_at DESC, task_id",
        )?;
        statement
            .query_map([], |row| {
                let value = row.get::<_, String>(0)?;
                serde_json::from_str(&value).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Lists the canonical Keeper tasks or the Member's last durable projection,
    /// depending on the local role. No network or Jira operation occurs.
    ///
    /// # Errors
    /// Returns an error for invalid membership, corrupt snapshots, or unavailable storage.
    pub fn list_visible_apiary_tasks(&self) -> Result<Vec<ApiaryTask>, TaskStoreError> {
        let LocalApiaryContext::Federated { apiary, local_role } = self.local_apiary_context()?
        else {
            return Ok(Vec::new());
        };
        if local_role == LocalApiaryRole::Member {
            return self.list_local_apiary_tasks();
        }
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT id, apiary_id, source, title, description, priority, state,
                    home_node_id, home_hive_id, revision, created_at, updated_at,
                    closure_evidence, wait_json
             FROM apiary_tasks WHERE apiary_id = ?1
             ORDER BY CASE state WHEN 'completed' THEN 1 ELSE 0 END, updated_at DESC, id",
        )?;
        statement
            .query_map([apiary.id.to_string()], apiary_task_from_row)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Materializes one Keeper-canonical task as private executable work in
    /// the owning Member Hive and assigns it to one local non-Queen worker.
    /// Exact retries return the original bridge and never duplicate work.
    ///
    /// # Errors
    /// Rejects non-Members, work owned by another Hive, work that is no longer
    /// Ready, unsettled shared commands, unknown/private-Queen workers, invalid
    /// time, or unavailable storage.
    #[allow(clippy::too_many_lines)] // Validation, task creation, assignment, and the durable bridge must commit atomically.
    pub fn materialize_local_apiary_task_execution(
        &self,
        apiary_task_id: ApiaryTaskId,
        worker_id: WorkerId,
        now: i64,
    ) -> Result<LocalApiaryTaskExecution, TaskStoreError> {
        if now < 0 {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let identity = self.local_hive_identity()?;
        let LocalApiaryContext::Federated { local_role, .. } = self.local_apiary_context()? else {
            return Err(TaskStoreError::InvalidFederationTask);
        };
        if local_role != LocalApiaryRole::Member {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if let Some(existing) = local_apiary_task_execution(&transaction, apiary_task_id)? {
            transaction.commit()?;
            return Ok(existing);
        }
        let receipt_json = transaction.query_row(
            "SELECT receipt_json FROM local_federation_membership
             WHERE singleton = 1 AND state = 'active'",
            [],
            |row| row.get::<_, String>(0),
        )?;
        let membership: swarm_domain::FederationMembershipReceipt =
            serde_json::from_str(&receipt_json)
                .map_err(|_| TaskStoreError::InvalidFederationTask)?;
        let snapshot_json = transaction
            .query_row(
                "SELECT snapshot_json FROM local_apiary_tasks WHERE task_id = ?1",
                [apiary_task_id.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .ok_or(TaskStoreError::InvalidFederationTask)?;
        let shared: ApiaryTask = serde_json::from_str(&snapshot_json)
            .map_err(|_| TaskStoreError::InvalidFederationTask)?;
        if shared.home_hive_id != Some(identity.hive.id)
            || shared.home_node_id != Some(membership.payload.member_node_id)
            || shared.state != TaskState::Ready
        {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let unsettled_command = transaction.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM local_apiary_task_commands
                 WHERE task_id = ?1 AND (
                     state IN ('queued','conflict','rejected') OR
                     (state = 'applied' AND expected_revision >= ?2)
                 )
             )",
            params![apiary_task_id.to_string(), shared.revision],
            |row| row.get::<_, bool>(0),
        )?;
        if unsettled_command {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let (workspace, active_session): (String, Option<String>) = transaction
            .query_row(
                "SELECT profile.workspace, session.session_id
                 FROM worker_profiles profile
                 LEFT JOIN worker_sessions session
                   ON session.worker_id = profile.id AND session.ended_at IS NULL
                 WHERE profile.id = ?1 AND profile.hive_id = ?2
                   AND profile.role != 'queen' AND profile.archived_at IS NULL",
                params![worker_id.to_string(), identity.hive.id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(TaskStoreError::WorkerNotFound)?;
        let local_task_id = TaskId::new();
        transaction.execute(
            "INSERT INTO tasks
                (id, hive_id, title, description, priority, workspace, state,
                 assigned_worker_id, position, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'ready', ?7,
                     COALESCE((SELECT MAX(position) + 1 FROM tasks WHERE hive_id = ?2), 0),
                     ?8, ?8)",
            params![
                local_task_id.to_string(),
                identity.hive.id.to_string(),
                shared.title,
                shared.description,
                shared.priority.to_string(),
                workspace,
                worker_id.to_string(),
                now,
            ],
        )?;
        transaction.execute(
            "INSERT INTO task_activity
                (task_id, kind, to_state, actor_kind, actor_id, occurred_at)
             VALUES (?1, 'created', 'ready', ?2, NULL, ?3)",
            params![
                local_task_id.to_string(),
                TaskActivityActorKind::System.to_string(),
                now,
            ],
        )?;
        transaction.execute(
            "INSERT INTO task_activity
                (task_id, kind, actor_kind, actor_id, occurred_at)
             VALUES (?1, 'assigned', ?2, NULL, ?3)",
            params![
                local_task_id.to_string(),
                TaskActivityActorKind::System.to_string(),
                now,
            ],
        )?;
        if let Some(session_id) = active_session {
            let queued: i64 = transaction.query_row(
                "SELECT COUNT(*) FROM task_dispatches WHERE state IN ('queued','dispatching')",
                [],
                |row| row.get(0),
            )?;
            if queued >= 256 {
                return Err(TaskStoreError::TaskDispatchQueueFull);
            }
            let assignment_id = uuid::Uuid::now_v7().to_string();
            transaction.execute(
                "INSERT INTO task_assignments (id, task_id, worker_session_id, assigned_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![assignment_id, local_task_id.to_string(), session_id, now],
            )?;
            transaction.execute(
                "INSERT INTO task_dispatches
                    (assignment_id, task_id, worker_id, state, updated_at)
                 VALUES (?1, ?2, ?3, 'queued', ?4)",
                params![
                    assignment_id,
                    local_task_id.to_string(),
                    worker_id.to_string(),
                    now,
                ],
            )?;
        }
        transaction.execute(
            "INSERT INTO local_apiary_task_executions
                (apiary_task_id, local_task_id, worker_id, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                apiary_task_id.to_string(),
                local_task_id.to_string(),
                worker_id.to_string(),
                now,
            ],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(LocalApiaryTaskExecution {
            apiary_task_id,
            local_task_id,
            worker_id,
            state: TaskState::Ready,
            created_at: now,
        })
    }

    /// Lists only the private execution bridges stored by this Hive.
    ///
    /// # Errors
    /// Returns an error when local state is corrupt or unavailable.
    pub fn list_local_apiary_task_executions(
        &self,
    ) -> Result<Vec<LocalApiaryTaskExecution>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT execution.apiary_task_id, execution.local_task_id,
                    execution.worker_id, task.state, execution.created_at
             FROM local_apiary_task_executions execution
             JOIN tasks task ON task.id = execution.local_task_id
             ORDER BY execution.created_at DESC, execution.apiary_task_id",
        )?;
        statement
            .query_map([], local_apiary_task_execution_from_row)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Applies one authenticated, revision-checked Member command on Keeper.
    /// Exact retries return the original durable receipt; altered replays fail.
    /// Jira is never read or mutated on this path.
    ///
    /// # Errors
    /// Rejects invalid credentials, foreign/malformed commands, altered replay,
    /// capacity exhaustion, corrupt state, and unavailable persistence.
    #[allow(clippy::too_many_lines)] // One transaction deliberately owns authentication, idempotency, mutation, event, and receipt.
    pub fn apply_federation_task_command(
        &self,
        node_credential: &str,
        command: &FederationTaskCommand,
        now: i64,
    ) -> Result<FederationTaskCommandReceipt, TaskStoreError> {
        validate_federation_task_command(command, now)?;
        let identity = self.local_hive_identity()?;
        let credential = decode_node_credential(node_credential)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let member = authenticate_member_credential(&transaction, &identity, &credential, now)?;
        if command.apiary_id != member.apiary {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let command_json =
            serde_json::to_string(command).map_err(|_| TaskStoreError::InvalidFederationTask)?;
        let existing = transaction
            .query_row(
                "SELECT member_node_id, command_json, receipt_json
                 FROM apiary_task_commands WHERE command_id = ?1",
                [command.id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        if let Some((member_node_id, prior_command, receipt_json)) = existing {
            if member_node_id != member.node.to_string() || prior_command != command_json {
                return Err(TaskStoreError::InvalidFederationTask);
            }
            return serde_json::from_str(&receipt_json)
                .map_err(|_| TaskStoreError::InvalidFederationTask);
        }
        let command_count = transaction.query_row(
            "SELECT COUNT(*) FROM apiary_task_commands WHERE apiary_id = ?1",
            [member.apiary.to_string()],
            |row| row.get::<_, usize>(0),
        )?;
        if command_count >= MAX_APIARY_TASK_COMMANDS {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let mut task = transaction
            .query_row(
                "SELECT id, apiary_id, source, title, description, priority, state,
                        home_node_id, home_hive_id, revision, created_at, updated_at,
                        closure_evidence, wait_json
                 FROM apiary_tasks WHERE apiary_id = ?1 AND id = ?2",
                params![member.apiary.to_string(), command.task_id.to_string()],
                apiary_task_from_row,
            )
            .optional()?;
        // ⚠️ FILING IS A CREATE, SO IT BRANCHES BEFORE EVERYTHING BELOW, which
        // all assumes the task already exists. The member minted the id, which
        // is what makes a retry idempotent: the second attempt finds the task
        // and returns Applied rather than minting a duplicate.
        if command.kind == FederationTaskCommandKind::File {
            let outcome = apply_member_filing(&transaction, &member, command, task.as_ref(), now)?;
            let task_revision = transaction
                .query_row(
                    "SELECT revision FROM apiary_tasks WHERE id = ?1 AND apiary_id = ?2",
                    params![command.task_id.to_string(), member.apiary.to_string()],
                    |row| row.get::<_, u64>(0),
                )
                .optional()?;
            let receipt = insert_task_command_receipt(
                &transaction,
                &member,
                command,
                &command_json,
                outcome,
                task_revision,
                now,
            )?;
            transaction.commit()?;
            return Ok(receipt);
        }
        let outcome = match task.as_mut() {
            None => FederationTaskCommandOutcome::Rejected,
            Some(task) if task.revision != command.expected_revision => {
                FederationTaskCommandOutcome::Conflict
            }
            Some(task) => match command.kind {
                FederationTaskCommandKind::Claim if command.target_state.is_none() => {
                    if task.home_node_id.is_some() || task.state == TaskState::Completed {
                        FederationTaskCommandOutcome::Conflict
                    } else {
                        task.home_node_id = Some(member.node);
                        task.home_hive_id = Some(member.hive);
                        FederationTaskCommandOutcome::Applied
                    }
                }
                FederationTaskCommandKind::Transition => {
                    let Some(target) = command.target_state else {
                        return Err(TaskStoreError::InvalidFederationTask);
                    };
                    // A changed wait on work that is already Blocked is
                    // Blocked to Blocked. No other move is to the same state.
                    let wait_update =
                        task.state == TaskState::Blocked && target == TaskState::Blocked;
                    if task.home_node_id != Some(member.node)
                        || task.home_hive_id != Some(member.hive)
                    {
                        FederationTaskCommandOutcome::Conflict
                    } else if !shared_ledger_allows(task.state, target) && !wait_update {
                        FederationTaskCommandOutcome::Rejected
                    } else {
                        task.state = target;
                        // Leaving Blocked ends the wait, as it does at the Hive.
                        task.wait = command
                            .wait
                            .clone()
                            .filter(|_| target == TaskState::Blocked)
                            .map(|wait| wait.sent_by(member.hive));
                        FederationTaskCommandOutcome::Applied
                    }
                }
                FederationTaskCommandKind::Claim | FederationTaskCommandKind::File => {
                    FederationTaskCommandOutcome::Rejected
                }
            },
        };
        if outcome == FederationTaskCommandOutcome::Applied {
            let task = task.as_mut().ok_or(TaskStoreError::InvalidFederationTask)?;
            task.revision = task
                .revision
                .checked_add(1)
                .ok_or(TaskStoreError::InvalidFederationTask)?;
            task.updated_at = now;
            // ⚠️ THE EVIDENCE LANDS IN THE SAME UPDATE AS THE CLOSURE, so no
            // reader can ever see one without the other. Written only when the
            // command carries it, so an ordinary transition cannot blank what a
            // closure already recorded.
            if task.state == TaskState::Completed
                && let Some(evidence) = command.closure.as_ref()
                && let Ok(encoded) = serde_json::to_string(evidence)
            {
                task.closure_evidence = Some(evidence.clone());
                transaction.execute(
                    "UPDATE apiary_tasks SET closure_evidence = ?1 WHERE id = ?2",
                    params![encoded, task.id.to_string()],
                )?;
            }
            let changed = transaction.execute(
                "UPDATE apiary_tasks SET state = ?1, home_node_id = ?2,
                        home_hive_id = ?3, revision = ?4, updated_at = ?5, wait_json = ?9
                 WHERE id = ?6 AND apiary_id = ?7 AND revision = ?8",
                params![
                    task.state.to_string(),
                    task.home_node_id.map(|id| id.to_string()),
                    task.home_hive_id.map(|id| id.to_string()),
                    task.revision,
                    now,
                    task.id.to_string(),
                    task.apiary_id.to_string(),
                    command.expected_revision,
                    wait_json(task.wait.as_ref())?,
                ],
            )?;
            if changed != 1 {
                return Err(TaskStoreError::InvalidFederationTask);
            }
            insert_task_event(&transaction, task, now)?;
        }
        let task_revision = task.as_ref().map(|task| task.revision);
        let receipt = insert_task_command_receipt(
            &transaction,
            &member,
            command,
            &command_json,
            outcome,
            task_revision,
            now,
        )?;
        transaction.commit()?;
        Ok(receipt)
    }

    /// Queues an offline-safe claim of one unassigned Keeper task for this
    /// Member Hive. Repeated clicks reuse the same queued command.
    ///
    /// # Errors
    /// Rejects non-Members, stale/owned/completed tasks, capacity exhaustion,
    /// and unavailable persistence.
    pub fn queue_federation_task_claim(
        &self,
        task_id: ApiaryTaskId,
        now: i64,
    ) -> Result<FederationTaskOutboxEntry, TaskStoreError> {
        self.queue_federation_task_command(task_id, FederationTaskCommandKind::Claim, None, now)
    }

    /// Returns claimed work that was never actually started, so a Hive that
    /// slept or died holding it does not hold it forever.
    ///
    /// ⚠️ THE CLAIM WAS A PERMANENT HOLD UNTIL THIS EXISTED. `Claim` set
    /// `home_node_id` and nothing ever cleared it — no expiry, no release. This
    /// task's own description asks for "EXPIRY RECOVERY when a Hive sleeps or
    /// dies mid-work" and calls it "what stops a reservation becoming a
    /// permanent hold"; it was exactly that permanent hold.
    ///
    /// ⚠️ ONLY WORK THAT NEVER STARTED IS RECLAIMED, which is the whole safety
    /// of it. A claim is the first phase; the Hive CONFIRMS it by moving the
    /// task out of `draft`/`ready` into real work, and from then on the hold is
    /// durable and this never touches it. Reclaiming active work would yank a
    /// task off a Hive mid-deploy, which is a worse failure than the one being
    /// fixed.
    ///
    /// ⚠️ A NOTE ON THE BOUND, because an amendment says to reuse the Jira
    /// claim number and I am not. `FEDERATION_CLAIM_RESERVATION_SECONDS` is two
    /// minutes, and that is a reserve-then-confirm handshake between machines —
    /// not the time a Hive needs to pick work up. The federation pass alone is
    /// paced at sixty seconds, so two minutes would routinely strip claims off
    /// Hives that were doing nothing wrong. What IS reused is the two-PHASE
    /// SHAPE. The number is anchored instead to `STALE_OWNED_WORK_SECONDS`, the
    /// thirty minutes this fleet already uses to call owned work stale, so a
    /// claim lapses on the same clock the local board already judges by rather
    /// than a second one invented here.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn reclaim_unstarted_apiary_claims(&self, now: i64) -> Result<usize, TaskStoreError> {
        let identity = self.local_hive_identity()?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let keeper = transaction
            .query_row(
                "SELECT id FROM apiaries WHERE keeper_operator_id = ?1 AND collapsed_at IS NULL",
                params![identity.operator.id.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(apiary_id) = keeper else {
            // Only Keeper owns these rows. A member reclaiming from its own
            // projection would be deciding for the Apiary.
            return Ok(0);
        };
        let lapsed = transaction
            .prepare(
                "SELECT id, apiary_id, source, title, description, priority, state,
                        home_node_id, home_hive_id, revision, created_at, updated_at,
                        closure_evidence, wait_json
                 FROM apiary_tasks
                 WHERE apiary_id = ?1 AND home_node_id IS NOT NULL
                   AND state IN ('draft','ready') AND updated_at <= ?2",
            )?
            .query_map(
                params![apiary_id, now.saturating_sub(UNSTARTED_CLAIM_SECONDS)],
                apiary_task_from_row,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let mut released = 0;
        for mut task in lapsed {
            task.home_node_id = None;
            task.home_hive_id = None;
            task.revision = task
                .revision
                .checked_add(1)
                .ok_or(TaskStoreError::InvalidFederationTask)?;
            task.updated_at = now;
            transaction.execute(
                "UPDATE apiary_tasks
                 SET home_node_id = NULL, home_hive_id = NULL, revision = ?1, updated_at = ?2
                 WHERE id = ?3",
                params![task.revision, now, task.id.to_string()],
            )?;
            // ⚠️ AN EVENT, NOT A QUIET UPDATE. Every member syncs the board from
            // this feed, so a release that wrote no event would leave every
            // other Hive believing the work is still taken — which is the
            // permanent hold again, distributed.
            insert_task_event(&transaction, &task, now)?;
            released += 1;
        }
        transaction.commit()?;
        Ok(released)
    }

    /// Queues one cross-Hive filing: work that belongs to a repository some
    /// other Hive owns.
    ///
    /// ⚠️ THIS IS WHAT THE MOTIVATING FAILURE HAD NO WAY TO DO. On 2026-09-20 a
    /// worker filed bfg-watchfaces work naming the foreign workspace correctly
    /// and it landed as a local draft, because a member had no route to the
    /// shared board at all — relocation is Keeper-only and the command kinds
    /// were Claim and Transition. The facts were right and the place was wrong.
    ///
    /// ⚠️ THE ID IS MINTED HERE, BEFORE ANY NETWORK I/O, and that is what makes
    /// a retry idempotent rather than a duplicate: the second attempt finds the
    /// task Keeper already created under the same id. Journal-then-send is the
    /// same shape every other federation command uses.
    ///
    /// # Errors
    /// Rejects non-Members, empty content, capacity exhaustion, and unavailable
    /// persistence.
    pub fn queue_federation_task_filing(
        &self,
        repository: &str,
        title: &str,
        description: &str,
        priority: TaskPriority,
        now: i64,
    ) -> Result<FederationTaskOutboxEntry, TaskStoreError> {
        let title = title.trim();
        let description = description.trim();
        let repository = repository.trim();
        if now < 0 || title.is_empty() || title.len() > crate::MAX_TASK_TITLE_BYTES {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        if repository.is_empty() {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let LocalApiaryContext::Federated { apiary, local_role } = self.local_apiary_context()?
        else {
            return Err(TaskStoreError::InvalidFederationTask);
        };
        if local_role != LocalApiaryRole::Member {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let queued_count = transaction.query_row(
            "SELECT COUNT(*) FROM local_apiary_task_commands WHERE state = 'queued'",
            [],
            |row| row.get::<_, usize>(0),
        )?;
        if queued_count >= MAX_LOCAL_TASK_OUTBOX {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let command = FederationTaskCommand {
            id: FederationTaskCommandId::new(),
            apiary_id: apiary.id,
            task_id: ApiaryTaskId::new(),
            // The task does not exist yet, so there is no revision to expect.
            expected_revision: 0,
            kind: FederationTaskCommandKind::File,
            target_state: None,
            closure: None,
            wait: None,
            filing: Some(swarm_domain::FederationTaskFiling {
                title: title.to_owned(),
                description: description.to_owned(),
                priority,
                repository: repository.to_owned(),
            }),
            created_at: now,
        };
        let command_json =
            serde_json::to_string(&command).map_err(|_| TaskStoreError::InvalidFederationTask)?;
        transaction.execute(
            "INSERT INTO local_apiary_task_commands
                 (command_id, apiary_id, task_id, expected_revision, kind,
                  target_state, command_json, state, attempt_count, last_attempt_at,
                  receipt_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, 0, 'file', NULL, ?4, 'queued', 0, NULL, NULL, ?5, ?5)",
            params![
                command.id.to_string(),
                apiary.id.to_string(),
                command.task_id.to_string(),
                command_json,
                now
            ],
        )?;
        transaction.commit()?;
        Ok(FederationTaskOutboxEntry {
            command,
            state: FederationTaskOutboxState::Queued,
            attempt_count: 0,
            last_attempt_at: None,
            receipt: None,
        })
    }

    /// Queues an offline-safe lifecycle transition for one task already owned
    /// by this Member Hive.
    ///
    /// # Errors
    /// Rejects non-Members, foreign/stale tasks, invalid transitions, capacity
    /// exhaustion, and unavailable persistence.
    pub fn queue_federation_task_transition(
        &self,
        task_id: ApiaryTaskId,
        target_state: TaskState,
        now: i64,
    ) -> Result<FederationTaskOutboxEntry, TaskStoreError> {
        self.queue_federation_task_command(
            task_id,
            FederationTaskCommandKind::Transition,
            Some(target_state),
            now,
        )
    }

    /// Converts durable local task intent into at most one next legal Keeper
    /// transition per linked task. A newer transition is not staged until the
    /// prior receipt has appeared in the canonical Member projection.
    ///
    /// # Errors
    /// Rejects invalid Member state, corrupt projections, exhausted capacity,
    /// and unavailable persistence.
    pub fn prepare_local_apiary_task_lifecycle_commands(
        &self,
        now: i64,
    ) -> Result<usize, TaskStoreError> {
        self.require_local_federation_member()?;
        if now < 0 {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let identity = self.local_hive_identity()?;
        let LocalApiaryContext::Federated { apiary, local_role } = self.local_apiary_context()?
        else {
            return Err(TaskStoreError::InvalidFederationTask);
        };
        if local_role != LocalApiaryRole::Member {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let receipt_json = transaction.query_row(
            "SELECT receipt_json FROM local_federation_membership
             WHERE singleton = 1 AND state = 'active'",
            [],
            |row| row.get::<_, String>(0),
        )?;
        let membership: swarm_domain::FederationMembershipReceipt =
            serde_json::from_str(&receipt_json)
                .map_err(|_| TaskStoreError::InvalidFederationTask)?;
        let candidates = {
            let mut statement = transaction.prepare(
                "SELECT intent.apiary_task_id, intent.desired_state, task.snapshot_json
                 FROM local_apiary_task_lifecycle_intents intent
                 JOIN local_apiary_tasks task ON task.task_id = intent.apiary_task_id
                 ORDER BY intent.updated_at, intent.apiary_task_id LIMIT 100",
            )?;
            statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut staged = 0;
        for (task_id, desired_state, task_json) in candidates {
            let task_id = ApiaryTaskId::from_str(&task_id)
                .map_err(|_| TaskStoreError::InvalidFederationTask)?;
            let desired_state = TaskState::from_str(&desired_state)
                .map_err(|_| TaskStoreError::InvalidFederationTask)?;
            let task: ApiaryTask = serde_json::from_str(&task_json)
                .map_err(|_| TaskStoreError::InvalidFederationTask)?;
            if task.apiary_id != apiary.id
                || task.home_hive_id != Some(identity.hive.id)
                || task.home_node_id != Some(membership.payload.member_node_id)
            {
                return Err(TaskStoreError::InvalidFederationTask);
            }
            if task.state == desired_state {
                transaction.execute(
                    "DELETE FROM local_apiary_task_lifecycle_intents WHERE apiary_task_id = ?1",
                    [task_id.to_string()],
                )?;
                continue;
            }
            if command_outstanding(&transaction, task_id, task.revision)? {
                continue;
            }
            let Some(target_state) = next_lifecycle_transition(task.state, desired_state) else {
                continue;
            };
            let wait = local_wait(&transaction, task_id, identity.hive.id)?;
            insert_local_lifecycle_command(
                &transaction,
                apiary.id,
                task_id,
                task.revision,
                target_state,
                wait,
                now,
            )?;
            staged += 1;
        }
        staged += stage_wait_updates(&transaction, apiary.id, identity.hive.id, now)?;
        if staged > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(staged)
    }

    #[allow(clippy::too_many_lines)] // Validation and insertion stay in one transaction to preserve the offline command contract.
    fn queue_federation_task_command(
        &self,
        task_id: ApiaryTaskId,
        kind: FederationTaskCommandKind,
        target_state: Option<TaskState>,
        now: i64,
    ) -> Result<FederationTaskOutboxEntry, TaskStoreError> {
        self.require_local_federation_member()?;
        if now < 0 {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let identity = self.local_hive_identity()?;
        let LocalApiaryContext::Federated { apiary, local_role } = self.local_apiary_context()?
        else {
            return Err(TaskStoreError::InvalidFederationTask);
        };
        if local_role != LocalApiaryRole::Member {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if !transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_federation_membership
             WHERE singleton = 1 AND state = 'active')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(TaskStoreError::InvalidFederationSync);
        }
        let receipt_json = transaction.query_row(
            "SELECT receipt_json FROM local_federation_membership WHERE singleton = 1",
            [],
            |row| row.get::<_, String>(0),
        )?;
        let membership: swarm_domain::FederationMembershipReceipt =
            serde_json::from_str(&receipt_json)
                .map_err(|_| TaskStoreError::InvalidFederationTask)?;
        let task_json = transaction
            .query_row(
                "SELECT snapshot_json FROM local_apiary_tasks
                 WHERE task_id = ?1 AND apiary_id = ?2",
                params![task_id.to_string(), apiary.id.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .ok_or(TaskStoreError::InvalidFederationTask)?;
        let task: ApiaryTask =
            serde_json::from_str(&task_json).map_err(|_| TaskStoreError::InvalidFederationTask)?;
        let has_local_execution = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_apiary_task_executions WHERE apiary_task_id = ?1)",
            [task_id.to_string()],
            |row| row.get::<_, bool>(0),
        )?;
        match kind {
            FederationTaskCommandKind::Claim
                if target_state.is_none()
                    && task.home_node_id.is_none()
                    && task.state != TaskState::Completed => {}
            FederationTaskCommandKind::Transition
                if !has_local_execution
                    && task.home_hive_id == Some(identity.hive.id)
                    && task.home_node_id == Some(membership.payload.member_node_id)
                    && target_state
                        .is_some_and(|target| shared_ledger_allows(task.state, target)) => {}
            _ => return Err(TaskStoreError::InvalidFederationTask),
        }
        let target_value = target_state.map(|state| state.to_string());
        if let Some(existing) = transaction
            .query_row(
                "SELECT command_json, state, attempt_count, last_attempt_at, receipt_json
                 FROM local_apiary_task_commands
                 WHERE task_id = ?1 AND kind = ?2
                   AND COALESCE(target_state, '') = COALESCE(?3, '') AND state = 'queued'
                 ORDER BY created_at ASC LIMIT 1",
                params![task_id.to_string(), kind.to_string(), target_value],
                federation_task_outbox_entry_from_row,
            )
            .optional()?
        {
            return Ok(existing);
        }
        let queued_count = transaction.query_row(
            "SELECT COUNT(*) FROM local_apiary_task_commands WHERE state = 'queued'",
            [],
            |row| row.get::<_, usize>(0),
        )?;
        if queued_count >= MAX_LOCAL_TASK_OUTBOX {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        transaction.execute(
            "DELETE FROM local_apiary_task_commands
             WHERE task_id = ?1 AND kind = ?2
               AND COALESCE(target_state, '') = COALESCE(?3, '')
               AND state IN ('conflict','rejected')",
            params![task_id.to_string(), kind.to_string(), target_value],
        )?;
        let command = FederationTaskCommand {
            id: FederationTaskCommandId::new(),
            apiary_id: apiary.id,
            task_id,
            expected_revision: task.revision,
            kind,
            target_state,
            filing: None,
            closure: closure_evidence_for(&transaction, task_id, target_state)?,
            // Only work running in this Hive has a local wait, and this path
            // is for work that is not.
            wait: None,
            created_at: now,
        };
        let command_json =
            serde_json::to_string(&command).map_err(|_| TaskStoreError::InvalidFederationTask)?;
        transaction.execute(
            "INSERT INTO local_apiary_task_commands
                (command_id, apiary_id, task_id, expected_revision, kind,
                 target_state, command_json, state, attempt_count, last_attempt_at,
                 receipt_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'queued', 0, NULL, NULL, ?8, ?8)",
            params![
                command.id.to_string(),
                command.apiary_id.to_string(),
                command.task_id.to_string(),
                command.expected_revision,
                command.kind.to_string(),
                command.target_state.map(|state| state.to_string()),
                command_json,
                now,
            ],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(FederationTaskOutboxEntry {
            command,
            state: FederationTaskOutboxState::Queued,
            attempt_count: 0,
            last_attempt_at: None,
            receipt: None,
        })
    }

    /// Returns the oldest bounded batch waiting to be sent to Keeper.
    ///
    /// # Errors
    /// Returns an error for invalid limits, corrupt state, or unavailable storage.
    pub fn pending_federation_task_commands(
        &self,
        limit: usize,
    ) -> Result<Vec<FederationTaskOutboxEntry>, TaskStoreError> {
        if limit == 0 || limit > MAX_FEDERATION_TASK_COMMAND_BATCH {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT command_json, state, attempt_count, last_attempt_at, receipt_json
             FROM local_apiary_task_commands WHERE state = 'queued'
             ORDER BY created_at ASC, command_id ASC LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).map_err(|_| TaskStoreError::InvalidFederationTask)?;
        statement
            .query_map([limit], federation_task_outbox_entry_from_row)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Records an outbound attempt before network I/O so a crash cannot erase
    /// evidence that the Keeper may have received the command.
    ///
    /// # Errors
    /// Rejects unknown/non-queued commands, invalid time, and persistence failures.
    pub fn record_federation_task_command_attempt(
        &self,
        command_id: FederationTaskCommandId,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        self.require_local_federation_member()?;
        if now < 0 {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE local_apiary_task_commands
             SET attempt_count = attempt_count + 1, last_attempt_at = ?1, updated_at = ?1
             WHERE command_id = ?2 AND state = 'queued'",
            params![now, command_id.to_string()],
        )?;
        if changed != 1 {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        Ok(())
    }

    /// Applies one Keeper receipt to the exact queued command. Exact receipt
    /// retries are harmless; mismatched receipts fail closed.
    ///
    /// # Errors
    /// Rejects unknown commands, altered receipts, invalid time, and storage failures.
    pub fn apply_federation_task_command_receipt(
        &self,
        receipt: &FederationTaskCommandReceipt,
        now: i64,
    ) -> Result<FederationTaskOutboxEntry, TaskStoreError> {
        self.require_local_federation_member()?;
        if now < 0 || receipt.processed_at < 0 {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let receipt_json =
            serde_json::to_string(receipt).map_err(|_| TaskStoreError::InvalidFederationTask)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let prior = transaction
            .query_row(
                "SELECT receipt_json FROM local_apiary_task_commands WHERE command_id = ?1",
                [receipt.command_id.to_string()],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .ok_or(TaskStoreError::InvalidFederationTask)?;
        if let Some(prior) = prior {
            if prior != receipt_json {
                return Err(TaskStoreError::InvalidFederationTask);
            }
        } else {
            let state = match receipt.outcome {
                FederationTaskCommandOutcome::Applied => FederationTaskOutboxState::Applied,
                FederationTaskCommandOutcome::Conflict => FederationTaskOutboxState::Conflict,
                FederationTaskCommandOutcome::Rejected => FederationTaskOutboxState::Rejected,
            };
            transaction.execute(
                "UPDATE local_apiary_task_commands
                 SET state = ?1, receipt_json = ?2, updated_at = ?3
                 WHERE command_id = ?4 AND state = 'queued'",
                params![
                    state.to_string(),
                    receipt_json,
                    now,
                    receipt.command_id.to_string(),
                ],
            )?;
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        let entry = transaction.query_row(
            "SELECT command_json, state, attempt_count, last_attempt_at, receipt_json
             FROM local_apiary_task_commands WHERE command_id = ?1",
            [receipt.command_id.to_string()],
            federation_task_outbox_entry_from_row,
        )?;
        transaction.execute(
            "DELETE FROM local_apiary_task_commands WHERE command_id IN (
                 SELECT command_id FROM local_apiary_task_commands WHERE state = 'applied'
                 ORDER BY updated_at DESC, command_id DESC LIMIT -1 OFFSET 512
             )",
            [],
        )?;
        transaction.commit()?;
        Ok(entry)
    }

    /// Returns a bounded operator-visible outbox with queued and attention
    /// records first. No transport secrets are present.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable persistence.
    pub fn list_federation_task_outbox(
        &self,
    ) -> Result<Vec<FederationTaskOutboxEntry>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT command_json, state, attempt_count, last_attempt_at, receipt_json
             FROM local_apiary_task_commands
             ORDER BY CASE state WHEN 'queued' THEN 0 WHEN 'conflict' THEN 1
                       WHEN 'rejected' THEN 2 ELSE 3 END,
                      updated_at DESC, command_id DESC LIMIT 100",
        )?;
        statement
            .query_map([], federation_task_outbox_entry_from_row)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Returns content-free queue and attention counts for Member UI.
    ///
    /// # Errors
    /// Returns an error for unavailable persistence.
    pub fn federation_task_outbox_status(
        &self,
    ) -> Result<FederationTaskOutboxStatus, TaskStoreError> {
        let connection = self.connection()?;
        let (queued_count, conflict_count, rejected_count, last_attempt_at) = connection
            .query_row(
                "SELECT
                SUM(CASE WHEN state = 'queued' THEN 1 ELSE 0 END),
                SUM(CASE WHEN state = 'conflict' THEN 1 ELSE 0 END),
                SUM(CASE WHEN state = 'rejected' THEN 1 ELSE 0 END),
                MAX(last_attempt_at)
             FROM local_apiary_task_commands",
                [],
                |row| {
                    Ok((
                        row.get::<_, Option<usize>>(0)?.unwrap_or(0),
                        row.get::<_, Option<usize>>(1)?.unwrap_or(0),
                        row.get::<_, Option<usize>>(2)?.unwrap_or(0),
                        row.get::<_, Option<i64>>(3)?,
                    ))
                },
            )?;
        Ok(FederationTaskOutboxStatus {
            queued_count,
            conflict_count,
            rejected_count,
            last_attempt_at,
        })
    }
}

/// Inserts one already-authorized Keeper task and its first ordered event in
/// the caller's transaction. Authorization remains the caller's responsibility.
/// The content of a shared task, bundled so this stops growing an argument per
/// field. `state` joined it when relocation needed a task's real state carried
/// across instead of the hardcoded `Ready` every earlier caller wanted, and
/// `wait` so a relocated Blocked task keeps saying why (ADR 0119).
#[derive(Clone)]
pub(crate) struct NewApiaryTask<'a> {
    pub(crate) title: &'a str,
    pub(crate) description: &'a str,
    pub(crate) priority: TaskPriority,
    pub(crate) state: TaskState,
    /// What it waits for, when it starts Blocked.
    pub(crate) wait: Option<ApiaryTaskWait>,
}

pub(crate) fn insert_apiary_task_for_hive(
    transaction: &rusqlite::Transaction<'_>,
    apiary_id: ApiaryId,
    content: NewApiaryTask<'_>,
    home_hive_id: Option<HiveId>,
    now: i64,
) -> Result<ApiaryTask, TaskStoreError> {
    let NewApiaryTask {
        title,
        description,
        priority,
        state,
        wait,
    } = content;
    let wait = wait.filter(|_| state == TaskState::Blocked);
    let home_node_id = home_hive_id
        .map(|hive_id| {
            let raw_node_id = transaction
                .query_row(
                    "SELECT member_node_id FROM apiary_federation_memberships
                     WHERE apiary_id = ?1 AND member_hive_id = ?2 AND state = 'active'",
                    params![apiary_id.to_string(), hive_id.to_string()],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .ok_or(TaskStoreError::InvalidFederationTask)?;
            parse_domain_id::<FederationNodeId>(&raw_node_id).map_err(TaskStoreError::from)
        })
        .transpose()?;
    let task = ApiaryTask {
        id: ApiaryTaskId::new(),
        apiary_id,
        source: ApiaryTaskSource::Swarm,
        title: title.to_owned(),
        description: description.to_owned(),
        priority,
        state,
        home_node_id,
        home_hive_id,
        revision: 1,
        // Nothing is closed at creation, so there is nothing to stand on yet.
        closure_evidence: None,
        wait,
        created_at: now,
        updated_at: now,
    };
    let count = transaction.query_row(
        "SELECT COUNT(*) FROM apiary_tasks WHERE apiary_id = ?1",
        [apiary_id.to_string()],
        |row| row.get::<_, usize>(0),
    )?;
    if count >= MAX_APIARY_TASKS {
        return Err(TaskStoreError::InvalidFederationTask);
    }
    // ⚠️ THE ROW TAKES THE STATE THE EVENT CARRIES. It said 'ready' whatever
    // the caller asked for, so a relocated task was right in the feed and wrong
    // on the Keeper's own board, and a test reading the returned value could
    // not see it.
    transaction.execute(
        "INSERT INTO apiary_tasks
            (id, apiary_id, source, title, description, priority, state,
             home_node_id, home_hive_id, revision, created_at, updated_at, wait_json)
         VALUES (?1, ?2, 'swarm', ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?9, ?10)",
        params![
            task.id.to_string(),
            task.apiary_id.to_string(),
            task.title,
            task.description,
            task.priority.to_string(),
            task.state.to_string(),
            task.home_node_id.map(|id| id.to_string()),
            task.home_hive_id.map(|id| id.to_string()),
            now,
            wait_json(task.wait.as_ref())?,
        ],
    )?;
    insert_task_event(transaction, &task, now)?;
    Ok(task)
}

fn validate_apiary_task(task: &ApiaryTask, apiary_id: ApiaryId) -> Result<(), TaskStoreError> {
    if task.apiary_id != apiary_id
        || task.source != ApiaryTaskSource::Swarm
        || task.title.trim().is_empty()
        || task.title.len() > MAX_TASK_TITLE_BYTES
        || task.description.len() > MAX_TASK_DESCRIPTION_BYTES
        || task.revision == 0
        || task.created_at < 0
        || task.updated_at < task.created_at
        || task.home_node_id.is_some() != task.home_hive_id.is_some()
    {
        return Err(TaskStoreError::InvalidFederationTask);
    }
    Ok(())
}

fn validate_federation_task_command(
    command: &FederationTaskCommand,
    now: i64,
) -> Result<(), TaskStoreError> {
    // ⚠️ A FILING EXPECTS NO REVISION, because it creates the task. Every other
    // kind acts on something that already has one, which is why the zero check
    // was right until now — and why relaxing it for `file` alone keeps it right
    // for the rest.
    let filing = matches!(command.kind, FederationTaskCommandKind::File);
    if now < 0
        || command.created_at < 0
        || command.created_at > now
        || (!filing && command.expected_revision == 0)
        || (filing && (command.expected_revision != 0 || command.filing.is_none()))
        || (!filing && command.filing.is_some())
        || matches!(command.kind, FederationTaskCommandKind::Claim)
            && command.target_state.is_some()
        || matches!(command.kind, FederationTaskCommandKind::Transition)
            && command.target_state.is_none()
        || filing && command.target_state.is_some()
        || command.wait.as_ref().is_some_and(|wait| {
            command.kind != FederationTaskCommandKind::Transition
                || command.target_state != Some(TaskState::Blocked)
                || !wait.is_well_formed()
        })
    {
        return Err(TaskStoreError::InvalidFederationTask);
    }
    Ok(())
}

/// A wait as the `wait_json` column holds it.
fn wait_json(wait: Option<&ApiaryTaskWait>) -> Result<Option<String>, TaskStoreError> {
    wait.map(serde_json::to_string)
        .transpose()
        .map_err(|_| TaskStoreError::InvalidFederationTask)
}

fn insert_task_event(
    transaction: &rusqlite::Transaction<'_>,
    task: &ApiaryTask,
    now: i64,
) -> Result<(), TaskStoreError> {
    let snapshot_json =
        serde_json::to_string(task).map_err(|_| TaskStoreError::InvalidFederationTask)?;
    transaction.execute(
        "INSERT INTO apiary_task_events
            (apiary_id, sequence, task_id, task_revision, snapshot_json, occurred_at)
         VALUES (
            ?1,
            (SELECT COALESCE(MAX(sequence), 0) + 1
             FROM apiary_task_events WHERE apiary_id = ?1),
            ?2, ?3, ?4, ?5
         )",
        params![
            task.apiary_id.to_string(),
            task.id.to_string(),
            task.revision,
            snapshot_json,
            now,
        ],
    )?;
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insert_task_command_receipt(
    transaction: &rusqlite::Transaction<'_>,
    member: &crate::federation::MemberCredentialContext,
    command: &FederationTaskCommand,
    command_json: &str,
    outcome: FederationTaskCommandOutcome,
    task_revision: Option<u64>,
    now: i64,
) -> Result<FederationTaskCommandReceipt, TaskStoreError> {
    let receipt = FederationTaskCommandReceipt {
        command_id: command.id,
        outcome,
        task_revision,
        processed_at: now,
        reason: None,
    };
    let receipt_json =
        serde_json::to_string(&receipt).map_err(|_| TaskStoreError::InvalidFederationTask)?;
    transaction.execute(
        "INSERT INTO apiary_task_commands
            (command_id, apiary_id, task_id, member_node_id, member_hive_id,
             member_operator_id, command_json, outcome, receipt_json, processed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            command.id.to_string(),
            command.apiary_id.to_string(),
            command.task_id.to_string(),
            member.node.to_string(),
            member.hive.to_string(),
            member.operator.to_string(),
            command_json,
            outcome.to_string(),
            receipt_json,
            now,
        ],
    )?;
    Ok(receipt)
}

/// `apiary_tasks` learns the abandoned state, because local state is mirrored here.
///
/// `publish_local_apiary_task` writes `task.state.to_string()` straight into
/// this column, so a CHECK that does not know a state is not a stale comment --
/// it is a constraint violation the moment anyone abandons a federated task.
/// The local `tasks` rebuild alone would have shipped that bug.
///
/// A rebuild, because `SQLite` cannot alter a CHECK. Three tables hold a
/// foreign key into `apiary_tasks(id)`, so `legacy_alter_table` is ON for the
/// rename:
/// that leaves their REFERENCES clauses naming `apiary_tasks`, which is what
/// makes them land on the new table instead of following the old one.
pub(super) fn migrate_abandoned_apiary_task_state(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    // Absent and unmigrated are different answers -- see the note on
    // `migrate_abandoned_state`. A database being migrated forward from an
    // early version has no apiary tables yet, and rebuilding one that is not
    // there fails the whole open.
    let table_exists: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'apiary_tasks')",
        [],
        |row| row.get(0),
    )?;
    let already: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
         WHERE type = 'table' AND name = 'apiary_tasks' AND sql LIKE '%abandoned%')",
        [],
        |row| row.get(0),
    )?;
    // AND ITS FOREIGN KEY TARGETS. Rebuilding means re-issuing this table's
    // CREATE, which names `apiaries` and `hives`; the rename that precedes it
    // reparses the schema and fails outright when either is absent. That is not
    // hypothetical -- the schema-v23 test migrates a database forward that has
    // apiary_tasks and neither of them, and it failed here first.
    let targets_exist: bool = transaction.query_row(
        "SELECT (SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name IN ('apiaries','hives')) = 2",
        [],
        |row| row.get(0),
    )?;
    if !table_exists || !targets_exist || already {
        return Ok(());
    }
    transaction.execute_batch(
        "DROP INDEX IF EXISTS apiary_tasks_by_apiary_state;
         PRAGMA legacy_alter_table = ON;
         ALTER TABLE apiary_tasks RENAME TO apiary_tasks_v109;
         CREATE TABLE apiary_tasks (
             id TEXT PRIMARY KEY,
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             source TEXT NOT NULL CHECK (source = 'swarm'),
             title TEXT NOT NULL,
             description TEXT NOT NULL DEFAULT '',
             priority TEXT NOT NULL CHECK (priority IN ('low','normal','high','urgent')),
             state TEXT NOT NULL CHECK (state IN ('draft','ready','active','blocked','review','completed','abandoned')),
             home_node_id TEXT,
             home_hive_id TEXT REFERENCES hives(id),
             revision INTEGER NOT NULL CHECK (revision > 0),
             created_at INTEGER NOT NULL CHECK (created_at >= 0),
             updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
             CHECK ((home_node_id IS NULL) = (home_hive_id IS NULL))
         );
         INSERT INTO apiary_tasks
             (id, apiary_id, source, title, description, priority, state,
              home_node_id, home_hive_id, revision, created_at, updated_at)
         SELECT id, apiary_id, source, title, description, priority, state,
                home_node_id, home_hive_id, revision, created_at, updated_at
           FROM apiary_tasks_v109;
         DROP TABLE apiary_tasks_v109;
         CREATE INDEX apiary_tasks_by_apiary_state
             ON apiary_tasks(apiary_id, state, updated_at DESC);
         PRAGMA legacy_alter_table = OFF;",
    )
}

/// Records whether this member's Keeper takes a changed wait (ADR 0119),
/// creating the sync row at `cursor` if there is none yet.
fn record_keeper_accepts_wait_updates(
    transaction: &rusqlite::Transaction<'_>,
    cursor: i64,
    accepts: bool,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "INSERT INTO local_apiary_task_sync (singleton, cursor, keeper_accepts_wait_updates)
         VALUES (1, ?1, ?2)
         ON CONFLICT(singleton) DO UPDATE SET
            keeper_accepts_wait_updates = excluded.keeper_accepts_wait_updates",
        params![cursor, accepts],
    )?;
    Ok(())
}

/// Whether shared task `task_id` has a command this Hive is still waiting on:
/// one not yet sent, one the Keeper refused, or one applied that the Member
/// projection, still at `revision`, has not caught up with.
fn command_outstanding(
    transaction: &rusqlite::Transaction<'_>,
    task_id: ApiaryTaskId,
    revision: u64,
) -> Result<bool, TaskStoreError> {
    Ok(transaction.query_row(
        "SELECT EXISTS(
             SELECT 1 FROM local_apiary_task_commands
             WHERE task_id = ?1 AND (
                 state IN ('queued','conflict','rejected') OR
                 (state = 'applied' AND expected_revision >= ?2)
             )
         )",
        params![task_id.to_string(), revision],
        |row| row.get::<_, bool>(0),
    )?)
}

/// The wait on the local task running shared task `task_id`, as the Apiary
/// carries it from `hive`. `None` unless that task is Blocked with a wait.
fn local_wait(
    transaction: &rusqlite::Transaction<'_>,
    task_id: ApiaryTaskId,
    hive: HiveId,
) -> Result<Option<ApiaryTaskWait>, TaskStoreError> {
    let json: Option<String> = transaction
        .query_row(
            concat!(
                "SELECT ",
                crate::task_waits::current_wait_json!(),
                " FROM local_apiary_task_executions execution
                  JOIN tasks t ON t.id = execution.local_task_id
                  WHERE execution.apiary_task_id = ?1"
            ),
            [task_id.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    shared_wait(json.as_deref(), hive)
}

/// A local wait read as `current_wait_json!` writes it, as the Apiary carries
/// it from `hive`.
fn shared_wait(json: Option<&str>, hive: HiveId) -> Result<Option<ApiaryTaskWait>, TaskStoreError> {
    json.map(serde_json::from_str::<swarm_domain::TaskWaitView>)
        .transpose()
        .map(|view| view.map(|view| ApiaryTaskWait::from_local(&view, hive)))
        .map_err(|_| TaskStoreError::InvalidFederationTask)
}

/// Stages Blocked to Blocked for each Blocked shared task whose wait at the
/// Keeper is not its local task's wait. This is how a wait typed after the
/// block, a block that came back and was blocked again before the Keeper
/// heard, and work blocked before this release reach the other Hives.
///
/// ⚠️ ONLY WHEN THE KEEPER SAID IT TAKES THEM. An older Keeper refuses the
/// move, and a refused command stops this Hive staging anything more for that
/// task, so its state would freeze at the Keeper. Without the flag, the wait
/// still travels with the next block.
fn stage_wait_updates(
    transaction: &rusqlite::Transaction<'_>,
    apiary_id: ApiaryId,
    hive: HiveId,
    now: i64,
) -> Result<usize, TaskStoreError> {
    let accepts = transaction
        .query_row(
            "SELECT keeper_accepts_wait_updates FROM local_apiary_task_sync WHERE singleton = 1",
            [],
            |row| row.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false);
    if !accepts {
        return Ok(0);
    }
    let candidates = {
        let mut statement = transaction.prepare(concat!(
            "SELECT execution.apiary_task_id, shared.snapshot_json, ",
            crate::task_waits::current_wait_json!(),
            " FROM local_apiary_task_executions execution
              JOIN local_apiary_tasks shared ON shared.task_id = execution.apiary_task_id
              JOIN tasks t ON t.id = execution.local_task_id
              WHERE t.state = 'blocked'
                AND json_extract(shared.snapshot_json, '$.state') = 'blocked'
                AND NOT EXISTS (
                    SELECT 1 FROM local_apiary_task_lifecycle_intents intent
                    WHERE intent.apiary_task_id = execution.apiary_task_id
                )
              ORDER BY execution.apiary_task_id LIMIT 100"
        ))?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut staged = 0;
    for (task_id, snapshot, local) in candidates {
        let task_id =
            ApiaryTaskId::from_str(&task_id).map_err(|_| TaskStoreError::InvalidFederationTask)?;
        let task: ApiaryTask =
            serde_json::from_str(&snapshot).map_err(|_| TaskStoreError::InvalidFederationTask)?;
        let wait = shared_wait(local.as_deref(), hive)?;
        if task.home_hive_id != Some(hive)
            || task.wait == wait
            || command_outstanding(transaction, task_id, task.revision)?
        {
            continue;
        }
        insert_local_lifecycle_command(
            transaction,
            apiary_id,
            task_id,
            task.revision,
            TaskState::Blocked,
            wait,
            now,
        )?;
        staged += 1;
    }
    Ok(staged)
}

/// Whether the Apiary's shared ledger accepts a move. It holds no
/// prerequisites or decision links, so a shared draft has nothing it could
/// wait behind, and Draft to Blocked stays refused there even though a Hive's
/// own board admits it behind unfinished work (ADR 0152). Active to Ready is a
/// Hive's own too (ADR 0270): work set aside stays Active there, and a Keeper on
/// an older release would refuse the move. So is Blocked to Completed (ADR
/// 0311): the ledger walks it through Active and Review, as it always has.
fn shared_ledger_allows(current: TaskState, target: TaskState) -> bool {
    current.can_transition_to(target)
        && !matches!(
            (current, target),
            (TaskState::Draft, TaskState::Blocked)
                | (TaskState::Active, TaskState::Ready)
                | (TaskState::Blocked, TaskState::Completed)
        )
}

fn next_lifecycle_transition(current: TaskState, desired: TaskState) -> Option<TaskState> {
    if current == desired {
        return None;
    }
    if shared_ledger_allows(current, desired) {
        return Some(desired);
    }
    match desired {
        TaskState::Active => matches!(
            current,
            TaskState::Ready | TaskState::Blocked | TaskState::Review
        )
        .then_some(TaskState::Active),
        TaskState::Blocked => (current == TaskState::Review).then_some(TaskState::Active),
        // Reached the same way Review is: a peer that wants work parked for a
        // release still has to walk it through the states that precede one.
        TaskState::AwaitingRelease | TaskState::Review | TaskState::Completed => {
            if matches!(current, TaskState::Ready | TaskState::Blocked) {
                Some(TaskState::Active)
            } else if current == TaskState::Active {
                Some(TaskState::Review)
            } else {
                None
            }
        }
        TaskState::Ready => (current == TaskState::Review)
            .then_some(TaskState::Active)
            .or_else(|| (current == TaskState::Active).then_some(TaskState::Blocked)),
        // NEITHER HAS AN INTERMEDIATE HOP, for opposite reasons. Nothing walks
        // toward Draft, because work does not go back to being unfiled. And
        // nothing needs to walk toward Abandoned: it is directly reachable from
        // every unfinished state, so `can_transition_to` above has already
        // returned it, and anything arriving here is asking to abandon work
        // that is already terminal -- which would mean reopening closed work in
        // order to close it again.
        TaskState::Draft | TaskState::Abandoned => None,
    }
}

fn insert_local_lifecycle_command(
    transaction: &rusqlite::Transaction<'_>,
    apiary_id: ApiaryId,
    task_id: ApiaryTaskId,
    expected_revision: u64,
    target_state: TaskState,
    wait: Option<ApiaryTaskWait>,
    now: i64,
) -> Result<FederationTaskOutboxEntry, TaskStoreError> {
    let queued_count = transaction.query_row(
        "SELECT COUNT(*) FROM local_apiary_task_commands WHERE state = 'queued'",
        [],
        |row| row.get::<_, usize>(0),
    )?;
    if queued_count >= MAX_LOCAL_TASK_OUTBOX {
        return Err(TaskStoreError::InvalidFederationTask);
    }
    let command = FederationTaskCommand {
        id: FederationTaskCommandId::new(),
        apiary_id,
        task_id,
        expected_revision,
        kind: FederationTaskCommandKind::Transition,
        target_state: Some(target_state),
        filing: None,
        // ⚠️ THE CLOSURE PATH RUNS THROUGH HERE, not the queue-a-transition
        // builder. Wiring the evidence to only one of the two left the real
        // closure carrying nothing, and the test caught it — a mechanism that
        // exists on the path nobody takes is worth exactly nothing.
        closure: closure_evidence_for(transaction, task_id, Some(target_state))?,
        wait: wait.filter(|_| target_state == TaskState::Blocked),
        created_at: now,
    };
    let command_json =
        serde_json::to_string(&command).map_err(|_| TaskStoreError::InvalidFederationTask)?;
    transaction.execute(
        "INSERT INTO local_apiary_task_commands
            (command_id, apiary_id, task_id, expected_revision, kind,
             target_state, command_json, state, attempt_count, last_attempt_at,
             receipt_json, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'transition', ?5, ?6, 'queued', 0, NULL, NULL, ?7, ?7)",
        params![
            command.id.to_string(),
            command.apiary_id.to_string(),
            command.task_id.to_string(),
            command.expected_revision,
            target_state.to_string(),
            command_json,
            now,
        ],
    )?;
    Ok(FederationTaskOutboxEntry {
        command,
        state: FederationTaskOutboxState::Queued,
        attempt_count: 0,
        last_attempt_at: None,
        receipt: None,
    })
}

fn federation_task_outbox_entry_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<FederationTaskOutboxEntry> {
    let command_json = row.get::<_, String>(0)?;
    let command = serde_json::from_str(&command_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let state = FederationTaskOutboxState::from_str(&row.get::<_, String>(1)?)
        .map_err(|_| rusqlite::Error::InvalidQuery)?;
    let receipt = row
        .get::<_, Option<String>>(4)?
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
    Ok(FederationTaskOutboxEntry {
        command,
        state,
        attempt_count: row.get(2)?,
        last_attempt_at: row.get(3)?,
        receipt,
    })
}

fn apiary_task_event_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ApiaryTaskEvent> {
    let snapshot = row.get::<_, String>(1)?;
    let task = serde_json::from_str(&snapshot).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(ApiaryTaskEvent {
        sequence: row.get(0)?,
        task,
    })
}

fn apiary_task_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ApiaryTask> {
    let source = match row.get::<_, String>(2)?.as_str() {
        "swarm" => ApiaryTaskSource::Swarm,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(ApiaryTask {
        id: ApiaryTaskId::from_str(&row.get::<_, String>(0)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        apiary_id: parse_domain_id(&row.get::<_, String>(1)?)?,
        source,
        title: row.get(3)?,
        description: row.get(4)?,
        priority: TaskPriority::from_str(&row.get::<_, String>(5)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        state: TaskState::from_str(&row.get::<_, String>(6)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        closure_evidence: row
            .get::<_, Option<String>>(12)
            .ok()
            .flatten()
            .and_then(|json| serde_json::from_str(&json).ok()),
        wait: row
            .get::<_, Option<String>>(13)
            .ok()
            .flatten()
            .and_then(|json| serde_json::from_str(&json).ok()),
        home_node_id: row
            .get::<_, Option<String>>(7)?
            .map(|value| parse_domain_id(&value))
            .transpose()?,
        home_hive_id: row
            .get::<_, Option<String>>(8)?
            .map(|value| parse_domain_id(&value))
            .transpose()?,
        revision: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

fn local_apiary_task_execution(
    transaction: &rusqlite::Transaction<'_>,
    apiary_task_id: ApiaryTaskId,
) -> Result<Option<LocalApiaryTaskExecution>, TaskStoreError> {
    transaction
        .query_row(
            "SELECT execution.apiary_task_id, execution.local_task_id,
                    execution.worker_id, task.state, execution.created_at
             FROM local_apiary_task_executions execution
             JOIN tasks task ON task.id = execution.local_task_id
             WHERE execution.apiary_task_id = ?1",
            [apiary_task_id.to_string()],
            local_apiary_task_execution_from_row,
        )
        .optional()
        .map_err(Into::into)
}

fn local_apiary_task_execution_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<LocalApiaryTaskExecution> {
    Ok(LocalApiaryTaskExecution {
        apiary_task_id: parse_domain_id(&row.get::<_, String>(0)?)?,
        local_task_id: parse_domain_id(&row.get::<_, String>(1)?)?,
        worker_id: parse_domain_id(&row.get::<_, String>(2)?)?,
        state: TaskState::from_str(&row.get::<_, String>(3)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        created_at: row.get(4)?,
    })
}

pub(super) fn migrate_federation_tasks(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS apiary_tasks (
             id TEXT PRIMARY KEY,
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             source TEXT NOT NULL CHECK (source = 'swarm'),
             title TEXT NOT NULL,
             description TEXT NOT NULL DEFAULT '',
             priority TEXT NOT NULL CHECK (priority IN ('low','normal','high','urgent')),
             state TEXT NOT NULL CHECK (state IN ('draft','ready','active','blocked','review','completed')),
             home_node_id TEXT,
             home_hive_id TEXT REFERENCES hives(id),
             revision INTEGER NOT NULL CHECK (revision > 0),
             created_at INTEGER NOT NULL CHECK (created_at >= 0),
             updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
             CHECK ((home_node_id IS NULL) = (home_hive_id IS NULL))
         );
         CREATE INDEX IF NOT EXISTS apiary_tasks_by_apiary_state
             ON apiary_tasks(apiary_id, state, updated_at DESC);
         CREATE TABLE IF NOT EXISTS apiary_task_events (
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             sequence INTEGER NOT NULL CHECK (sequence > 0),
             task_id TEXT NOT NULL REFERENCES apiary_tasks(id),
             task_revision INTEGER NOT NULL CHECK (task_revision > 0),
             snapshot_json TEXT NOT NULL,
             occurred_at INTEGER NOT NULL CHECK (occurred_at >= 0),
             PRIMARY KEY (apiary_id, sequence),
             UNIQUE (task_id, task_revision)
         );
         CREATE INDEX IF NOT EXISTS apiary_task_events_feed
             ON apiary_task_events(apiary_id, sequence);
         CREATE TABLE IF NOT EXISTS local_apiary_tasks (
             task_id TEXT PRIMARY KEY,
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             revision INTEGER NOT NULL CHECK (revision > 0),
             snapshot_json TEXT NOT NULL,
             last_event_sequence INTEGER NOT NULL CHECK (last_event_sequence > 0),
             updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
         );
         CREATE TABLE IF NOT EXISTS local_apiary_task_sync (
             singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
             cursor INTEGER NOT NULL CHECK (cursor >= 0),
             last_applied_at INTEGER CHECK (last_applied_at >= 0)
         );
         PRAGMA user_version = 47;",
    )
}

pub(super) fn migrate_federation_task_commands(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS apiary_task_commands (
             command_id TEXT PRIMARY KEY,
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             task_id TEXT NOT NULL REFERENCES apiary_tasks(id),
             member_node_id TEXT NOT NULL,
             member_hive_id TEXT NOT NULL REFERENCES hives(id),
             member_operator_id TEXT NOT NULL,
             command_json TEXT NOT NULL,
             outcome TEXT NOT NULL CHECK (outcome IN ('applied','conflict','rejected')),
             receipt_json TEXT NOT NULL,
             processed_at INTEGER NOT NULL CHECK (processed_at >= 0)
         );
         CREATE INDEX IF NOT EXISTS apiary_task_commands_by_apiary
             ON apiary_task_commands(apiary_id, processed_at DESC);
         CREATE TABLE IF NOT EXISTS local_apiary_task_commands (
             command_id TEXT PRIMARY KEY,
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             task_id TEXT NOT NULL,
             expected_revision INTEGER NOT NULL CHECK (expected_revision > 0),
             kind TEXT NOT NULL CHECK (kind IN ('claim','transition')),
             target_state TEXT CHECK (target_state IN ('draft','ready','active','blocked','review','completed')),
             command_json TEXT NOT NULL,
             state TEXT NOT NULL CHECK (state IN ('queued','applied','conflict','rejected')),
             attempt_count INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
             last_attempt_at INTEGER CHECK (last_attempt_at >= 0),
             receipt_json TEXT,
             created_at INTEGER NOT NULL CHECK (created_at >= 0),
             updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
             CHECK ((kind = 'claim' AND target_state IS NULL) OR
                    (kind = 'transition' AND target_state IS NOT NULL))
         );
         CREATE INDEX IF NOT EXISTS local_apiary_task_commands_queue
             ON local_apiary_task_commands(state, created_at, command_id);
         PRAGMA user_version = 48;",
    )
}

pub(super) fn migrate_local_apiary_task_executions(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS local_apiary_task_executions (
             apiary_task_id TEXT PRIMARY KEY,
             local_task_id TEXT NOT NULL UNIQUE REFERENCES tasks(id) ON DELETE CASCADE,
             worker_id TEXT NOT NULL REFERENCES worker_profiles(id),
             created_at INTEGER NOT NULL CHECK (created_at >= 0)
         );
         CREATE INDEX IF NOT EXISTS local_apiary_task_executions_by_worker
             ON local_apiary_task_executions(worker_id, created_at DESC);
         PRAGMA user_version = 56;",
    )
}

/// Keep all persisted federation lifecycle stages aligned with `TaskState`.
/// The owning migration transaction has foreign keys disabled and checks them
/// after commit. Create-copy-drop-rename preserves inbound reference names.
/// Neither command JSON, receipt identity nor pending local intent is rewritten.
pub(super) fn migrate_complete_lifecycle_states(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE apiary_tasks_v167 (
             id TEXT PRIMARY KEY,
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             source TEXT NOT NULL CHECK (source = 'swarm'),
             title TEXT NOT NULL,
             description TEXT NOT NULL DEFAULT '',
             priority TEXT NOT NULL CHECK (priority IN ('low','normal','high','urgent')),
             state TEXT NOT NULL CHECK (state IN ('draft','ready','active','blocked','review','awaiting_release','completed','abandoned')),
             home_node_id TEXT,
             home_hive_id TEXT REFERENCES hives(id),
             revision INTEGER NOT NULL CHECK (revision > 0),
             created_at INTEGER NOT NULL CHECK (created_at >= 0),
             updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
             CHECK ((home_node_id IS NULL) = (home_hive_id IS NULL))
         );
         -- ⚠️ NAMED COLUMNS, NOT `SELECT *`. A star here copies whatever the
         -- table happens to have, so the first column added by ANY later
         -- migration breaks this one — which is exactly what happened when
         -- closure_evidence landed. A historical rebuild must describe the
         -- shape it was written for.
         INSERT INTO apiary_tasks_v167
             (id, apiary_id, source, title, description, priority, state,
              home_node_id, home_hive_id, revision, created_at, updated_at)
         SELECT id, apiary_id, source, title, description, priority, state,
                home_node_id, home_hive_id, revision, created_at, updated_at
           FROM apiary_tasks;
         DROP TABLE apiary_tasks;
         ALTER TABLE apiary_tasks_v167 RENAME TO apiary_tasks;
         CREATE INDEX apiary_tasks_by_apiary_state
             ON apiary_tasks(apiary_id, state, updated_at DESC);
         CREATE TABLE local_apiary_task_commands_v167 (
             command_id TEXT PRIMARY KEY,
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             task_id TEXT NOT NULL,
             expected_revision INTEGER NOT NULL CHECK (expected_revision > 0),
             kind TEXT NOT NULL CHECK (kind IN ('claim','transition')),
             target_state TEXT CHECK (target_state IN ('draft','ready','active','blocked','review','awaiting_release','completed','abandoned')),
             command_json TEXT NOT NULL,
             state TEXT NOT NULL CHECK (state IN ('queued','applied','conflict','rejected')),
             attempt_count INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
             last_attempt_at INTEGER CHECK (last_attempt_at >= 0),
             receipt_json TEXT,
             created_at INTEGER NOT NULL CHECK (created_at >= 0),
             updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
             CHECK ((kind = 'claim' AND target_state IS NULL) OR
                    (kind = 'transition' AND target_state IS NOT NULL))
         );
         INSERT INTO local_apiary_task_commands_v167 SELECT * FROM local_apiary_task_commands;
         DROP TABLE local_apiary_task_commands;
         ALTER TABLE local_apiary_task_commands_v167 RENAME TO local_apiary_task_commands;
         CREATE INDEX local_apiary_task_commands_queue
             ON local_apiary_task_commands(state, created_at, command_id);
         CREATE TABLE local_apiary_task_lifecycle_intents_v167 (
             apiary_task_id TEXT PRIMARY KEY
                 REFERENCES local_apiary_task_executions(apiary_task_id) ON DELETE CASCADE,
             desired_state TEXT NOT NULL
                 CHECK (desired_state IN ('ready','active','blocked','review','awaiting_release','completed','abandoned')),
             updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
         );
         INSERT INTO local_apiary_task_lifecycle_intents_v167 SELECT * FROM local_apiary_task_lifecycle_intents;
         DROP TABLE local_apiary_task_lifecycle_intents;
         ALTER TABLE local_apiary_task_lifecycle_intents_v167 RENAME TO local_apiary_task_lifecycle_intents;
         PRAGMA user_version = 167;",
    )
}

pub(super) fn migrate_local_apiary_task_lifecycle_intents(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS local_apiary_task_lifecycle_intents (
             apiary_task_id TEXT PRIMARY KEY
                 REFERENCES local_apiary_task_executions(apiary_task_id) ON DELETE CASCADE,
             desired_state TEXT NOT NULL
                 CHECK (desired_state IN ('ready','active','blocked','review','completed')),
             updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
         );
         PRAGMA user_version = 57;",
    )
}

pub(super) fn record_local_apiary_task_lifecycle_intent(
    transaction: &rusqlite::Transaction<'_>,
    local_task_id: TaskId,
    desired_state: TaskState,
) -> rusqlite::Result<()> {
    if desired_state == TaskState::Draft {
        return Ok(());
    }
    transaction.execute(
        "INSERT INTO local_apiary_task_lifecycle_intents
             (apiary_task_id, desired_state, updated_at)
         SELECT apiary_task_id, ?2, unixepoch()
         FROM local_apiary_task_executions WHERE local_task_id = ?1
         ON CONFLICT(apiary_task_id) DO UPDATE SET
             desired_state = excluded.desired_state,
             updated_at = excluded.updated_at",
        params![local_task_id.to_string(), desired_state.to_string()],
    )?;
    Ok(())
}

impl TaskStore {
    /// Relocates one existing Hive task to the Apiary level, keeping its local
    /// record as the durable origin.
    ///
    /// This is the reverse of `materialize_local_apiary_task_execution`, which
    /// only ever ran Apiary -> a NEW local task. Nothing could take a task that
    /// already existed here and lift it up, which is the whole of 01a09b59-fad2.
    ///
    /// ⚠️ THE LOCAL TASK IS NOT DELETED OR RETIRED. Its history, evidence,
    /// decision links and Hive-side prerequisites all key on its id and stay
    /// exactly where they are; `apiary_task_local_origins` is how a reader gets
    /// back to them, and how rcg-ness survives a move that `ApiaryTask`
    /// deliberately cannot carry. The ticket forbids recreate-and-retire
    /// precisely because that orphans this.
    ///
    /// ⚠️ STATE TRAVELS. 474 of 530 live rcg-* tasks here are completed, so a
    /// relocation that reset state to Ready would republish 474 finished tasks
    /// as available work to every member Hive.
    ///
    /// Idempotent: relocating the same local task twice returns the Apiary task
    /// it already became rather than minting a second one.
    ///
    /// # Errors
    /// Rejects non-Keepers, a negative clock, an unknown or removed local task,
    /// and a local task already relocated under a different Apiary task.
    pub fn relocate_local_task_to_apiary(
        &self,
        local_task_id: TaskId,
        now: i64,
    ) -> Result<ApiaryTask, TaskStoreError> {
        if now < 0 {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let identity = self.local_hive_identity()?;
        let LocalApiaryContext::Federated { apiary, local_role } = self.local_apiary_context()?
        else {
            return Err(TaskStoreError::ApiaryKeeperRequired);
        };
        if local_role != LocalApiaryRole::Keeper
            || apiary.keeper_operator_id != identity.operator.id
        {
            return Err(TaskStoreError::ApiaryKeeperRequired);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let task = relocate_one(
            &transaction,
            apiary.id,
            identity.hive.id,
            local_task_id,
            now,
        )?;
        transaction.commit()?;
        Ok(task)
    }

    /// Relocates a WHOLE SET of Hive tasks in one transaction, carrying their
    /// prerequisite ordering up with them.
    ///
    /// ⚠️ A HALF-MOVED CHAIN IS NOT EXPRESSIBLE, which is the entire reason this
    /// exists beside the single-task call. An Apiary prerequisite edge may only
    /// join two Apiary tasks; if one end of a local edge moves and the other
    /// stays, the ordering can be written on neither side without meaning
    /// something false. Relocating D without B1b would silently drop "D waits
    /// for B1b" — and the SOA chain B1b -> D -> E -> F -> G -> H is six tasks
    /// whose links ARE the migration ordering.
    ///
    /// So the set must be CLOSED under the prerequisite relation: any edge with
    /// exactly one endpoint inside is refused, in either direction, and nothing
    /// is written. A caller that wants part of a chain must say so by naming the
    /// whole chain.
    ///
    /// # Errors
    /// Rejects non-Keepers, a negative clock, an unknown or removed task, and a
    /// set that would split a chain.
    pub fn relocate_local_tasks_to_apiary(
        &self,
        local_task_ids: &[TaskId],
        now: i64,
    ) -> Result<Vec<ApiaryTask>, TaskStoreError> {
        if now < 0 {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let identity = self.local_hive_identity()?;
        let LocalApiaryContext::Federated { apiary, local_role } = self.local_apiary_context()?
        else {
            return Err(TaskStoreError::ApiaryKeeperRequired);
        };
        if local_role != LocalApiaryRole::Keeper
            || apiary.keeper_operator_id != identity.operator.id
        {
            return Err(TaskStoreError::ApiaryKeeperRequired);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let moving: std::collections::BTreeSet<String> =
            local_task_ids.iter().map(ToString::to_string).collect();

        // THE CLOSURE CHECK, BEFORE ANYTHING IS WRITTEN. Every edge touching the
        // set is read first; one endpoint inside and one outside means the move
        // would split a chain, and the whole thing is refused.
        let mut statement = transaction.prepare(
            "SELECT task_id, prerequisite_id FROM task_prerequisites
             WHERE task_id = ?1 OR prerequisite_id = ?1",
        )?;
        let mut internal_edges: Vec<(String, String)> = Vec::new();
        for id in &moving {
            let rows = statement.query_map([id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (dependent, prerequisite) = row?;
                match (moving.contains(&dependent), moving.contains(&prerequisite)) {
                    (true, true) => internal_edges.push((dependent, prerequisite)),
                    _ => return Err(TaskStoreError::ApiaryRelocationWouldSplitChain),
                }
            }
        }
        drop(statement);
        internal_edges.sort();
        internal_edges.dedup();

        let mut relocated = Vec::with_capacity(local_task_ids.len());
        let mut shared_by_local = std::collections::BTreeMap::new();
        for local_task_id in local_task_ids {
            let task = relocate_one(
                &transaction,
                apiary.id,
                identity.hive.id,
                *local_task_id,
                now,
            )?;
            shared_by_local.insert(local_task_id.to_string(), task.id);
            relocated.push(task);
        }
        for (dependent, prerequisite) in internal_edges {
            // Both ends resolved from the SAME move, so an Apiary edge can never
            // be written against a local id.
            let (Some(dependent_id), Some(prerequisite_id)) = (
                shared_by_local.get(&dependent),
                shared_by_local.get(&prerequisite),
            ) else {
                return Err(TaskStoreError::ApiaryRelocationWouldSplitChain);
            };
            let reason: String = transaction.query_row(
                "SELECT reason FROM task_prerequisites
                 WHERE task_id = ?1 AND prerequisite_id = ?2",
                params![dependent, prerequisite],
                |row| row.get(0),
            )?;
            transaction.execute(
                "INSERT OR IGNORE INTO apiary_task_prerequisites
                    (task_id, prerequisite_id, reason, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    dependent_id.to_string(),
                    prerequisite_id.to_string(),
                    reason,
                    now
                ],
            )?;
        }
        transaction.commit()?;
        Ok(relocated)
    }

    /// The Apiary task one local task became, if it has been relocated.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable local state.
    pub fn relocated_apiary_task_for_local_task(
        &self,
        local_task_id: TaskId,
    ) -> Result<Option<ApiaryTask>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let found = relocated_apiary_task(&transaction, local_task_id)?;
        transaction.commit()?;
        Ok(found)
    }

    /// Records that one Keeper-canonical task must wait for another.
    ///
    /// # Errors
    /// Rejects a self-edge, an empty or oversized reason, a negative clock, and
    /// — the one that matters — either endpoint not being an Apiary task.
    pub fn record_apiary_task_prerequisite(
        &self,
        task_id: ApiaryTaskId,
        prerequisite_id: ApiaryTaskId,
        reason: &str,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let reason = reason.trim();
        if task_id == prerequisite_id
            || reason.is_empty()
            || reason.len() > MAX_APIARY_PREREQUISITE_REASON_BYTES
            || now < 0
        {
            return Err(TaskStoreError::InvalidFederationTask);
        }
        let connection = self.connection()?;
        // ⚠️ BOTH ENDPOINTS ARE ENFORCED BY THE FOREIGN KEYS, not by a check
        // here, and that is deliberate after measuring. I first wrote an
        // explicit `SELECT COUNT(*) FROM apiary_tasks WHERE id IN (?1,?2)`
        // guard and called it the load-bearing one. Ablating it changed
        // nothing: every test still passed, because connections open with
        // `PRAGMA foreign_keys = ON` and `REFERENCES apiary_tasks(id)` already
        // refuses an endpoint the Apiary does not have. Two guards where one
        // discriminates is the shape that hides a dead one, so the redundant
        // check is gone and the test now bites the foreign key itself.
        //
        // What it protects: a half-relocated chain would otherwise write an
        // edge pointing at a LOCAL task id, meaningless to another member and
        // reading as ordering that is being honoured when nothing honours it.
        // A missing edge is a gap you can see; a meaningless one is a lie.
        connection.execute(
            "INSERT OR IGNORE INTO apiary_task_prerequisites
                 (task_id, prerequisite_id, reason, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                task_id.to_string(),
                prerequisite_id.to_string(),
                reason,
                now
            ],
        )?;
        Ok(())
    }

    /// Where every cross-Hive dependency stands, including the dead ones.
    ///
    /// ⚠️ DERIVED, NEVER STORED. A standing computed from the upstream's state
    /// and its Hive's membership cannot go stale; a column saying "orphaned"
    /// would be a second copy of a fact that changes without anyone touching
    /// this table — a Hive departs and every cached answer is wrong with
    /// nothing to notice it. The whole failure this task guards against is
    /// state that has stopped matching reality.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable local state.
    pub fn apiary_prerequisite_standings(
        &self,
    ) -> Result<Vec<ApiaryPrerequisiteStatus>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT edge.task_id, edge.prerequisite_id, edge.reason,
                    upstream.state, upstream.home_hive_id,
                    EXISTS(
                        SELECT 1 FROM apiary_federation_memberships membership
                        WHERE membership.apiary_id = upstream.apiary_id
                          AND membership.member_hive_id = upstream.home_hive_id
                          AND membership.state = 'departed'
                    ) AS home_departed
             FROM apiary_task_prerequisites edge
             JOIN apiary_tasks upstream ON upstream.id = edge.prerequisite_id
             ORDER BY edge.created_at, edge.task_id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, bool>(5)?,
            ))
        })?;
        let mut standings = Vec::new();
        for row in rows {
            let (task, prerequisite, reason, state, home_hive, home_departed) = row?;
            // ⚠️ A DEPARTED HOME OUTRANKS AN OPEN STATE, and abandonment
            // outranks everything except completion. A completed upstream is
            // satisfied however its Hive ended up: the work was done, and
            // pretending otherwise because the doer later left would strand a
            // dependent for no reason.
            let standing = match state.as_str() {
                "completed" => PrerequisiteStanding::Satisfied,
                "abandoned" => PrerequisiteStanding::Orphaned {
                    cause: OrphanCause::UpstreamAbandoned,
                },
                _ if home_departed => PrerequisiteStanding::Orphaned {
                    cause: OrphanCause::HomeHiveDeparted,
                },
                _ => PrerequisiteStanding::Waiting,
            };
            standings.push(ApiaryPrerequisiteStatus {
                task_id: ApiaryTaskId::from_str(&task)
                    .map_err(|_| TaskStoreError::InvalidFederationTask)?,
                prerequisite_id: ApiaryTaskId::from_str(&prerequisite)
                    .map_err(|_| TaskStoreError::InvalidFederationTask)?,
                reason,
                upstream_home_hive_id: home_hive
                    .map(|id| HiveId::from_str(&id))
                    .transpose()
                    .map_err(|_| TaskStoreError::InvalidFederationTask)?,
                standing,
            });
        }
        Ok(standings)
    }

    /// The dependencies that will never be met, and the tasks they stranded.
    ///
    /// Each one is a Queen obligation carrying WHY: the reason the ordering was
    /// recorded, and what stopped being true about it.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable local state.
    pub fn orphaned_apiary_prerequisites(
        &self,
    ) -> Result<Vec<ApiaryPrerequisiteStatus>, TaskStoreError> {
        Ok(self
            .apiary_prerequisite_standings()?
            .into_iter()
            .filter(|edge| edge.standing.needs_attention())
            .collect())
    }

    /// Whether this Keeper-canonical task is still held back by live work.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable local state.
    pub fn apiary_task_is_blocked(&self, task_id: ApiaryTaskId) -> Result<bool, TaskStoreError> {
        let edges = self
            .apiary_prerequisite_standings()?
            .into_iter()
            .filter(|edge| edge.task_id == task_id)
            .collect::<Vec<_>>();
        Ok(blocked_by(&edges))
    }

    /// What one Keeper-canonical task is waiting on, oldest edge first.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable local state.
    pub fn apiary_task_prerequisites(
        &self,
        task_id: ApiaryTaskId,
    ) -> Result<Vec<ApiaryTaskId>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT prerequisite_id FROM apiary_task_prerequisites
             WHERE task_id = ?1 ORDER BY created_at, prerequisite_id",
        )?;
        let rows =
            statement.query_map(params![task_id.to_string()], |row| row.get::<_, String>(0))?;
        let mut prerequisites = Vec::new();
        for row in rows {
            prerequisites.push(
                ApiaryTaskId::from_str(&row?).map_err(|_| TaskStoreError::InvalidFederationTask)?,
            );
        }
        Ok(prerequisites)
    }
}

/// Gathers what this Hive stands on, at the moment it closes shared work.
///
/// ⚠️ READ HERE RATHER THAN PASSED IN, so the evidence is whatever the local
/// records actually say when the closure is journalled. A caller supplying it
/// could supply anything, and the point of mirroring is that a dependent Hive
/// can INSPECT the conclusion rather than take a Hive's word for it.
///
/// Returns `None` for anything that is not a closure — most transitions are
/// not, and attaching evidence to them would be noise that eventually reads as
/// meaning something.
fn closure_evidence_for(
    transaction: &rusqlite::Transaction<'_>,
    apiary_task_id: ApiaryTaskId,
    target_state: Option<TaskState>,
) -> Result<Option<swarm_domain::ApiaryClosureEvidence>, TaskStoreError> {
    if target_state != Some(TaskState::Completed) {
        return Ok(None);
    }
    let local: Option<String> = transaction
        .query_row(
            "SELECT local_task_id FROM local_apiary_task_executions WHERE apiary_task_id = ?1",
            params![apiary_task_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    // Shared work closed without ever being materialized locally has nothing to
    // show, and saying so honestly is better than an empty structure that reads
    // like evidence was gathered and found wanting.
    let Some(local) = local else {
        return Ok(None);
    };
    let commits = transaction
        .prepare("SELECT sha FROM task_commits WHERE task_id = ?1 ORDER BY recorded_at, sha")?
        .query_map(params![local.clone()], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let deployments = transaction
        .prepare(
            "SELECT reference FROM task_deployments WHERE task_id = ?1
             ORDER BY deployed_at, recorded_at",
        )?
        .query_map(params![local.clone()], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let no_deployment_reason: Option<String> = transaction
        .query_row(
            "SELECT reason FROM task_completion_exemptions WHERE task_id = ?1",
            params![local],
            |row| row.get(0),
        )
        .optional()?;
    Ok(Some(swarm_domain::ApiaryClosureEvidence {
        commits,
        deployments,
        no_deployment_reason,
    }))
}

/// A closure carries what the closing Hive stood on.
///
/// One nullable column rather than a side table: the evidence belongs to the
/// task, every member already projects the whole task through the ordered feed,
/// and a join would have meant teaching that feed a second thing to carry.
/// What Blocked shared work waits for (ADR 0119): the Keeper's copy, and
/// whether a member's Keeper takes a changed one.
pub(super) fn migrate_apiary_task_waits(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    crate::add_column_once(transaction, "apiary_tasks", "wait_json", "TEXT", version)?;
    crate::add_column_once(
        transaction,
        "local_apiary_task_sync",
        "keeper_accepts_wait_updates",
        "INTEGER NOT NULL DEFAULT 0 CHECK (keeper_accepts_wait_updates IN (0, 1))",
        version,
    )
}

pub(super) fn migrate_closure_evidence(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    // ⚠️ CONDITIONAL, BECAUSE A REWOUND `user_version` IS NOT A MISSING COLUMN.
    // Several tests model an older Hive by creating a current database and
    // setting `user_version` backwards, so this replays against a table that
    // already has the column. An unconditional ADD COLUMN fails there — and
    // would fail the same way on any database whose version was ever restored
    // from a copy, which is a real situation rather than only a test one.
    let present: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('apiary_tasks')
         WHERE name = 'closure_evidence')",
        [],
        |row| row.get(0),
    )?;
    if !present {
        transaction.execute_batch("ALTER TABLE apiary_tasks ADD COLUMN closure_evidence TEXT;")?;
    }
    transaction.pragma_update(None, "user_version", crate::CLOSURE_EVIDENCE_SCHEMA_MARKER)
}

/// A member may file work that does not exist yet, for a repo that may be
/// nobody's.
///
/// ⚠️ TWO REBUILDS, AND BOTH CONSTRAINTS WERE RIGHT UNTIL FILING EXISTED.
///
/// `local_apiary_task_commands` required `expected_revision > 0` and a kind of
/// claim or transition, because every command until now acted on a task that
/// already had a revision. A filing creates the task, so it has none to expect.
///
/// `apiary_task_commands.task_id` carried a foreign key to `apiary_tasks`. That
/// held while commands could only ever name an existing task — but a REFUSED
/// filing names one that was never created and never will be, and refusing to
/// record that receipt would lose both the audit and the idempotent retry. The
/// key goes; the column keeps its meaning.
pub(super) fn migrate_cross_hive_filing(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE local_apiary_task_commands_rebuilt (
             command_id TEXT PRIMARY KEY,
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             task_id TEXT NOT NULL,
             expected_revision INTEGER NOT NULL CHECK (expected_revision >= 0),
             kind TEXT NOT NULL CHECK (kind IN ('claim','transition','file')),
             target_state TEXT CHECK (target_state IN ('draft','ready','active','blocked','review','awaiting_release','completed','abandoned')),
             command_json TEXT NOT NULL,
             state TEXT NOT NULL CHECK (state IN ('queued','applied','conflict','rejected')),
             attempt_count INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
             last_attempt_at INTEGER CHECK (last_attempt_at >= 0),
             receipt_json TEXT,
             created_at INTEGER NOT NULL CHECK (created_at >= 0),
             updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
             CHECK ((kind = 'claim' AND target_state IS NULL) OR
                    (kind = 'transition' AND target_state IS NOT NULL) OR
                    (kind = 'file' AND target_state IS NULL))
         );
         INSERT INTO local_apiary_task_commands_rebuilt
             SELECT command_id, apiary_id, task_id, expected_revision, kind, target_state,
                    command_json, state, attempt_count, last_attempt_at, receipt_json,
                    created_at, updated_at
             FROM local_apiary_task_commands;
         DROP TABLE local_apiary_task_commands;
         ALTER TABLE local_apiary_task_commands_rebuilt
             RENAME TO local_apiary_task_commands;
         CREATE INDEX IF NOT EXISTS local_apiary_task_commands_queue
             ON local_apiary_task_commands(state, created_at, command_id);
         CREATE TABLE apiary_task_commands_rebuilt (
             command_id TEXT PRIMARY KEY,
             apiary_id TEXT NOT NULL REFERENCES apiaries(id),
             task_id TEXT NOT NULL,
             member_node_id TEXT NOT NULL,
             member_hive_id TEXT NOT NULL REFERENCES hives(id),
             member_operator_id TEXT NOT NULL,
             command_json TEXT NOT NULL,
             outcome TEXT NOT NULL CHECK (outcome IN ('applied','conflict','rejected')),
             receipt_json TEXT NOT NULL,
             processed_at INTEGER NOT NULL CHECK (processed_at >= 0)
         );
         INSERT INTO apiary_task_commands_rebuilt
             SELECT command_id, apiary_id, task_id, member_node_id, member_hive_id,
                    member_operator_id, command_json, outcome, receipt_json, processed_at
             FROM apiary_task_commands;
         DROP TABLE apiary_task_commands;
         ALTER TABLE apiary_task_commands_rebuilt RENAME TO apiary_task_commands;
         CREATE INDEX IF NOT EXISTS apiary_task_commands_by_apiary
             ON apiary_task_commands(apiary_id, processed_at DESC);",
    )?;
    transaction.pragma_update(None, "user_version", crate::CROSS_HIVE_FILING_SCHEMA_MARKER)
}

/// Puts one member's cross-Hive filing on the shared board, homed to the Hive
/// that reports the repository.
///
/// ⚠️ KEEPER RESOLVES THE OWNER, NOT THE FILER. The member names a repository;
/// Keeper holds the capability reports and decides who owns it. A member
/// choosing the destination would let two Hives disagree with no authority
/// between them, and would go stale the moment a repo moved.
///
/// ⚠️ NO OWNER MEANS REJECTED, NOT UNROUTED. Creating an unhomed shared ticket
/// for a repository nobody reports would put work on a board where no Hive can
/// act on it — which is the same disappearance as the bug this fixes, one level
/// up. The member keeps it locally instead, where at least its own operator
/// sees it.
fn apply_member_filing(
    transaction: &rusqlite::Transaction<'_>,
    member: &crate::federation::MemberCredentialContext,
    command: &FederationTaskCommand,
    existing: Option<&ApiaryTask>,
    now: i64,
) -> Result<FederationTaskCommandOutcome, TaskStoreError> {
    // A retry finds the task already there. Applied, not Conflict: the member
    // asked for a thing that is now true.
    if existing.is_some() {
        return Ok(FederationTaskCommandOutcome::Applied);
    }
    let Some(filing) = command.filing.as_ref() else {
        return Err(TaskStoreError::InvalidFederationTask);
    };
    let title = filing.title.trim();
    let description = filing.description.trim();
    let repository = filing.repository.trim();
    if title.is_empty() || title.len() > crate::MAX_TASK_TITLE_BYTES || repository.is_empty() {
        return Err(TaskStoreError::InvalidFederationTask);
    }
    let Some(owner) = repository_owner(transaction, member.apiary, repository)? else {
        return Ok(FederationTaskCommandOutcome::Rejected);
    };
    // Filing work at a Hive that is on its way out would be handing it to
    // nobody.
    if !transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM apiary_federation_memberships
         WHERE apiary_id = ?1 AND member_hive_id = ?2 AND state = 'active')",
        params![member.apiary.to_string(), owner.1.to_string()],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(FederationTaskCommandOutcome::Rejected);
    }
    transaction.execute(
        "INSERT INTO apiary_tasks
             (id, apiary_id, source, title, description, priority, state,
              home_node_id, home_hive_id, revision, created_at, updated_at)
         VALUES (?1, ?2, 'swarm', ?3, ?4, ?5, 'ready', ?6, ?7, 1, ?8, ?8)",
        params![
            command.task_id.to_string(),
            member.apiary.to_string(),
            title,
            description,
            filing.priority.to_string(),
            owner.0.to_string(),
            owner.1.to_string(),
            now,
        ],
    )?;
    let task = transaction.query_row(
        "SELECT id, apiary_id, source, title, description, priority, state,
                home_node_id, home_hive_id, revision, created_at, updated_at,
                closure_evidence, wait_json
         FROM apiary_tasks WHERE id = ?1",
        params![command.task_id.to_string()],
        apiary_task_from_row,
    )?;
    insert_task_event(transaction, &task, now)?;
    Ok(FederationTaskCommandOutcome::Applied)
}

/// The node and Hive reporting a worker for this repository, if any.
fn repository_owner(
    transaction: &rusqlite::Transaction<'_>,
    apiary_id: ApiaryId,
    repository: &str,
) -> Result<Option<(FederationNodeId, HiveId)>, TaskStoreError> {
    let mut statement = transaction.prepare(
        "SELECT node_id, payload_json FROM apiary_hive_capabilities WHERE apiary_id = ?1",
    )?;
    let rows = statement.query_map(params![apiary_id.to_string()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (node, payload) = row?;
        let payload: swarm_domain::HiveCapabilityPayload =
            serde_json::from_str(&payload).map_err(|_| TaskStoreError::InvalidFederationTask)?;
        if payload
            .workers
            .iter()
            .any(|worker| worker.repository.as_deref() == Some(repository))
        {
            return Ok(Some((
                FederationNodeId::from_str(&node)
                    .map_err(|_| TaskStoreError::InvalidFederationTask)?,
                payload.identity.hive_id,
            )));
        }
    }
    Ok(None)
}

/// How long a claimed-but-unstarted task stays held.
///
/// Anchored to `STALE_OWNED_WORK_SECONDS` in swarm-api — the thirty minutes
/// this fleet already uses to call owned work stale — rather than inventing a
/// second number for the same judgement.
const UNSTARTED_CLAIM_SECONDS: i64 = 30 * 60;

/// Matches `task_prerequisites.reason` at the Hive, so a relocated edge keeps
/// the sentence that explains why the ordering exists rather than truncating it.
const MAX_APIARY_PREREQUISITE_REASON_BYTES: usize = 2048;

/// One relocation inside a caller's transaction, so a bulk move is atomic
/// rather than a loop of independent commits that can stop half way.
fn relocate_one(
    transaction: &rusqlite::Transaction<'_>,
    apiary_id: ApiaryId,
    hive_id: HiveId,
    local_task_id: TaskId,
    now: i64,
) -> Result<ApiaryTask, TaskStoreError> {
    if let Some(existing) = relocated_apiary_task(transaction, local_task_id)? {
        return Ok(existing);
    }
    let (title, description, priority, state, wait): (
        String,
        String,
        String,
        String,
        Option<String>,
    ) = transaction
        .query_row(
            concat!(
                "SELECT t.title, t.description, t.priority, t.state, ",
                crate::task_waits::current_wait_json!(),
                " FROM tasks t
                  WHERE t.id = ?1 AND t.hive_id = ?2 AND t.removed_at IS NULL"
            ),
            params![local_task_id.to_string(), hive_id.to_string()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?
        .ok_or(TaskStoreError::NotFound)?;
    let priority =
        TaskPriority::from_str(&priority).map_err(|_| TaskStoreError::InvalidFederationTask)?;
    let state = TaskState::from_str(&state).map_err(|_| TaskStoreError::InvalidFederationTask)?;
    // home_hive_id stays None. Routing a shared task to a home Hive requires an
    // ACTIVE federation membership for it, and the Keeper is not a member of its
    // own Apiary -- so naming this Hive here would fail. Absent is also what the
    // model means by unclaimed: "the home Hive is absent until the Keeper or a
    // governed claim assigns it."
    let task = insert_apiary_task_for_hive(
        transaction,
        apiary_id,
        NewApiaryTask {
            title: &title,
            description: &description,
            priority,
            state,
            // A Blocked task keeps saying why after it moves.
            wait: shared_wait(wait.as_deref(), hive_id)?,
        },
        None,
        now,
    )?;
    transaction.execute(
        "INSERT INTO apiary_task_local_origins
            (apiary_task_id, local_task_id, relocated_at)
         VALUES (?1, ?2, ?3)",
        params![task.id.to_string(), local_task_id.to_string(), now],
    )?;
    Ok(task)
}

/// Reads back the Apiary task a local task was relocated into, so relocation
/// can be idempotent rather than minting a second shared task on a retry.
fn relocated_apiary_task(
    transaction: &rusqlite::Transaction<'_>,
    local_task_id: TaskId,
) -> Result<Option<ApiaryTask>, TaskStoreError> {
    let snapshot: Option<String> = transaction
        .query_row(
            "SELECT shared.snapshot_json FROM apiary_task_local_origins origin
             JOIN apiary_task_events shared
               ON shared.task_id = origin.apiary_task_id
             WHERE origin.local_task_id = ?1
             ORDER BY shared.task_revision DESC LIMIT 1",
            [local_task_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    snapshot
        .map(|json| {
            serde_json::from_str::<ApiaryTask>(&json)
                .map_err(|_| TaskStoreError::InvalidFederationTask)
        })
        .transpose()
}

/// Where a relocated Keeper-canonical task came from, so its Hive record stays
/// reachable after the move.
///
/// ⚠️ DELIBERATELY NOT `local_apiary_task_executions`, and the distinction is
/// load-bearing. That bridge means "a private worker in this Hive is WORKING
/// this shared task"; its `worker_id` is NOT NULL because an execution without
/// a worker is meaningless. Relocation asserts something different: "this
/// shared task USED TO BE that local task, and its history, evidence and
/// decision links are still over there."
///
/// MEASURED BEFORE CHOOSING. Of 530 live rcg-* tasks on this Hive, 23 have no
/// assigned worker — including ALL 11 drafts, and the operator put drafts
/// explicitly in scope ("any state includes draft, blocked, active, review,
/// completed, abandoned"). Reusing the execution bridge would therefore have
/// either refused those 23, losing exactly the record link that relocation
/// exists to preserve, or forced `worker_id` nullable and made 23 unworked
/// tasks read as under execution. Both are worse than one additive table.
///
/// Queen's routing note named the execution bridge for this; this is a
/// deviation, reported rather than taken quietly, and it serves the same
/// purpose she assigned it — `local_task_id` reaches the local task's workspace,
/// which is how rcg-ness survives a move without `ApiaryTask` ever carrying it.
pub(crate) fn migrate_apiary_task_local_origins(
    tx: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS apiary_task_local_origins (
             apiary_task_id TEXT PRIMARY KEY REFERENCES apiary_tasks(id),
             local_task_id TEXT NOT NULL UNIQUE REFERENCES tasks(id),
             relocated_at INTEGER NOT NULL CHECK (relocated_at >= 0)
         );
         CREATE INDEX IF NOT EXISTS apiary_task_local_origins_by_local
             ON apiary_task_local_origins(local_task_id);",
    )?;
    tx.pragma_update(
        None,
        "user_version",
        crate::APIARY_TASK_LOCAL_ORIGIN_SCHEMA_VERSION,
    )
}

/// Ordering between two Keeper-canonical tasks, so a prerequisite chain can
/// exist at the Apiary level instead of dying at the Hive boundary.
///
/// ⚠️ WHY THIS IS ALLOWED HERE WHEN WORKSPACE AND WORKER ARE NOT. `ApiaryTask`
/// deliberately omits repository, worker, terminal and provider — "this record
/// never leaves the home Hive". A prerequisite is not that kind of fact. It is
/// an ordering relation between two tasks that are ALREADY shared, so both
/// endpoints are things every member can see anyway, and it discloses nothing
/// about how either Hive does the work. Adding it does not widen the privacy
/// boundary; omitting it was the reason a relocated chain could not survive.
///
/// Filed from 01a09b59-fad2. The operator chose genuine relocation over
/// promotion-with-linkage, having been told in the question itself that
/// prerequisites could not follow. This is what makes that choice non-lossy
/// for the one thing that encodes real work ordering: the SOA chain
/// B1b -> D -> E -> F -> G -> H, where the links ARE the migration ordering.
///
/// BOTH ENDPOINTS MUST BE APIARY TASKS. A half-relocated chain would otherwise
/// record an edge to a local id that means nothing to another member, which is
/// worse than no edge because it reads as ordering that is being honoured.
pub(crate) fn migrate_apiary_task_prerequisites(
    tx: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS apiary_task_prerequisites (
             task_id TEXT NOT NULL REFERENCES apiary_tasks(id),
             prerequisite_id TEXT NOT NULL REFERENCES apiary_tasks(id),
             reason TEXT NOT NULL CHECK(length(CAST(reason AS BLOB)) BETWEEN 1 AND 2048),
             created_at INTEGER NOT NULL CHECK (created_at >= 0),
             PRIMARY KEY (task_id, prerequisite_id),
             CHECK (task_id != prerequisite_id)
         );
         CREATE INDEX IF NOT EXISTS apiary_task_prerequisites_by_target
             ON apiary_task_prerequisites(prerequisite_id, task_id);",
    )?;
    tx.pragma_update(
        None,
        "user_version",
        crate::APIARY_TASK_PREREQUISITES_SCHEMA_VERSION,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_domain::{
        FederationJoinAcceptance, FederationJoinReadiness, JiraConnectionState, ProviderKind,
        SharedWorkBackend, TaskActivityActor,
    };

    mod waits;

    /// The shared ledger has no prerequisites to wait behind, so the Draft to
    /// Blocked move a Hive's own board admits stays refused there, and the
    /// mirror never proposes it (ADR 0152). Every other move is the lifecycle's.
    #[test]
    fn the_shared_ledger_does_not_block_a_draft() {
        assert!(TaskState::Draft.can_transition_to(TaskState::Blocked));
        assert!(!shared_ledger_allows(TaskState::Draft, TaskState::Blocked));
        assert_eq!(
            next_lifecycle_transition(TaskState::Draft, TaskState::Blocked),
            None
        );
        assert!(shared_ledger_allows(TaskState::Draft, TaskState::Ready));
        assert!(shared_ledger_allows(TaskState::Ready, TaskState::Blocked));
        assert_eq!(
            next_lifecycle_transition(TaskState::Ready, TaskState::Blocked),
            Some(TaskState::Blocked)
        );
    }

    /// A Keeper on an older release refuses Active to Ready (ADR 0270), so work
    /// whose wait ended here before Keeper heard of it still walks to Ready there
    /// through Blocked.
    #[test]
    fn the_shared_ledger_takes_no_direct_move_from_active_to_ready() {
        assert!(TaskState::Active.can_transition_to(TaskState::Ready));
        assert!(!shared_ledger_allows(TaskState::Active, TaskState::Ready));
        assert_eq!(
            next_lifecycle_transition(TaskState::Active, TaskState::Ready),
            Some(TaskState::Blocked)
        );
        assert_eq!(
            next_lifecycle_transition(TaskState::Blocked, TaskState::Ready),
            Some(TaskState::Ready)
        );
    }

    /// A Keeper on an older release refuses Blocked to Completed (ADR 0311), so
    /// done Blocked work closed here walks there through Active and Review.
    #[test]
    fn the_shared_ledger_walks_done_blocked_work_through_review() {
        assert!(TaskState::Blocked.can_transition_to(TaskState::Completed));
        assert!(!shared_ledger_allows(
            TaskState::Blocked,
            TaskState::Completed
        ));
        assert_eq!(
            next_lifecycle_transition(TaskState::Blocked, TaskState::Completed),
            Some(TaskState::Active)
        );
        assert_eq!(
            next_lifecycle_transition(TaskState::Active, TaskState::Completed),
            Some(TaskState::Review)
        );
    }

    /// A second Hive joining a Keeper that already has one, so cross-Hive
    /// routing has somewhere to route TO.
    fn second_member(keeper: &TaskStore, now: i64) -> (TaskStore, FederationJoinAcceptance) {
        let member = TaskStore::in_memory().unwrap();
        let card = member.issue_hive_connection_card(now, 3_600).unwrap();
        keeper.pin_hive_candidate(&card, now).unwrap();
        let bundle = keeper
            .issue_apiary_invitation_bundle(
                card.payload.hive_id,
                "https://keeper.example.test/swarm",
                now,
                3_600,
            )
            .unwrap();
        let invitation = member
            .import_apiary_invitation_bundle(&bundle, now + 1)
            .unwrap();
        member
            .accept_federation_join_policy(invitation.invitation_id, 1, now + 2)
            .unwrap();
        let submission = member
            .prepare_federation_join_submission(
                invitation.invitation_id,
                &swarm_domain::FederationJoinReadiness {
                    jira_connection: swarm_domain::JiraConnectionState::Ready,
                    projects: Vec::new(),
                    blockers: Vec::new(),
                },
                now + 3,
            )
            .unwrap();
        let acceptance = keeper
            .consume_federation_join_submission(&submission, now + 4)
            .unwrap();
        member
            .apply_federation_join_acceptance(
                acceptance.receipt.payload.invitation_id,
                &acceptance,
                now + 5,
            )
            .unwrap();
        (member, acceptance)
    }

    fn joined_member(now: i64) -> (TaskStore, TaskStore, FederationJoinAcceptance) {
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let member = TaskStore::in_memory().expect("member");
        let identity = member.local_hive_identity().expect("identity");
        let card = member
            .issue_hive_connection_card(now + 1, 3_600)
            .expect("card");
        keeper.pin_hive_candidate(&card, now + 1).expect("pin");
        let bundle = keeper
            .issue_apiary_invitation_bundle(
                identity.hive.id,
                "https://keeper.example.test/swarm",
                now + 1,
                3_600,
            )
            .expect("invitation");
        let invitation = member
            .import_apiary_invitation_bundle(&bundle, now + 2)
            .expect("import");
        member
            .accept_federation_join_policy(invitation.invitation_id, 1, now + 3)
            .expect("policy");
        let submission = member
            .prepare_federation_join_submission(
                invitation.invitation_id,
                &FederationJoinReadiness {
                    jira_connection: JiraConnectionState::Ready,
                    projects: Vec::new(),
                    blockers: Vec::new(),
                },
                now + 4,
            )
            .expect("submission");
        let acceptance = keeper
            .consume_federation_join_submission(&submission, now + 5)
            .expect("acceptance");
        member
            .apply_federation_join_acceptance(
                acceptance.receipt.payload.invitation_id,
                &acceptance,
                now + 6,
            )
            .expect("join");
        (keeper, member, acceptance)
    }

    #[test]
    fn migration_creates_bounded_task_feed_tables() {
        let store = TaskStore::in_memory().expect("store");
        let connection = store.connection().expect("connection");
        let version = connection
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .expect("version");
        assert_eq!(version, super::super::CURRENT_SCHEMA_VERSION);
        for table in [
            "apiary_tasks",
            "apiary_task_events",
            "local_apiary_tasks",
            "local_apiary_task_sync",
            "apiary_task_commands",
            "local_apiary_task_commands",
            "local_apiary_task_executions",
            "local_apiary_task_lifecycle_intents",
        ] {
            let exists = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                    [table],
                    |row| row.get::<_, bool>(0),
                )
                .expect("table lookup");
            assert!(exists, "missing {table}");
        }
    }

    #[test]
    fn lifecycle_states_cross_member_outbox_keeper_and_projection() {
        let task_events = |store: &TaskStore| {
            store
                .list_control_room_events(0)
                .unwrap()
                .events
                .into_iter()
                .filter(|event| event.kind == ControlRoomEventKind::TasksChanged)
                .count()
        };
        for states in [
            vec![TaskState::Abandoned],
            vec![
                TaskState::Active,
                TaskState::Review,
                TaskState::AwaitingRelease,
                TaskState::Completed,
            ],
        ] {
            let now = 100_000;
            let (keeper, member, acceptance) = joined_member(now);
            let task = keeper
                .create_apiary_task_for_hive(
                    "Lifecycle regression",
                    "",
                    TaskPriority::Low,
                    Some(acceptance.receipt.payload.member_hive_id),
                    now + 10,
                )
                .unwrap();
            let page = keeper
                .federation_task_page(&acceptance.node_credential, 0, now + 11)
                .unwrap();
            member.apply_federation_task_page(&page, now + 11).unwrap();
            let projected_events = task_events(&member);
            assert!(projected_events > 0);
            member.apply_federation_task_page(&page, now + 12).unwrap();
            assert_eq!(task_events(&member), projected_events);
            for (index, target) in states.into_iter().enumerate() {
                let time = now + 20 + i64::try_from(index).unwrap() * 10;
                let member_before = task_events(&member);
                let keeper_before = task_events(&keeper);
                let command = member
                    .queue_federation_task_transition(task.id, target, time)
                    .unwrap();
                let retry = member
                    .queue_federation_task_transition(task.id, target, time + 1)
                    .unwrap();
                assert_eq!(command.command.id, retry.command.id);
                assert_eq!(task_events(&member), member_before + 1);
                let receipt = keeper
                    .apply_federation_task_command(
                        &acceptance.node_credential,
                        &command.command,
                        time + 2,
                    )
                    .unwrap();
                assert_eq!(receipt.outcome, FederationTaskCommandOutcome::Applied);
                assert_eq!(task_events(&keeper), keeper_before + 1);
                assert_eq!(
                    keeper
                        .apply_federation_task_command(
                            &acceptance.node_credential,
                            &command.command,
                            time + 3,
                        )
                        .unwrap(),
                    receipt
                );
                assert_eq!(task_events(&keeper), keeper_before + 1);
                member
                    .apply_federation_task_command_receipt(&receipt, time + 4)
                    .unwrap();
                member
                    .apply_federation_task_command_receipt(&receipt, time + 4)
                    .unwrap();
                assert_eq!(task_events(&member), member_before + 2);
                let page = keeper
                    .federation_task_page(&acceptance.node_credential, 0, time + 5)
                    .unwrap();
                member.apply_federation_task_page(&page, time + 5).unwrap();
                assert_eq!(task_events(&member), member_before + 3);
                assert_eq!(member.list_local_apiary_tasks().unwrap()[0].state, target);
                assert_eq!(
                    member.federation_task_outbox_status().unwrap().queued_count,
                    0
                );
            }
        }
    }

    #[test]
    fn lifecycle_schema_upgrade_preserves_rows_and_rolls_back_failure() {
        for fail in [false, true] {
            let mut connection = rusqlite::Connection::open_in_memory().unwrap();
            // Match TaskStore's migration owner, which disables enforcement
            // before beginning the atomic table-rebuild transaction.
            connection
                .pragma_update(None, "foreign_keys", "OFF")
                .unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE apiaries(id TEXT PRIMARY KEY);
                 CREATE TABLE hives(id TEXT PRIMARY KEY);
                 CREATE TABLE tasks(id TEXT PRIMARY KEY);
                 CREATE TABLE worker_profiles(id TEXT PRIMARY KEY);
                 INSERT INTO apiaries VALUES('apiary'); INSERT INTO hives VALUES('hive');
                 INSERT INTO tasks VALUES('local'); INSERT INTO worker_profiles VALUES('worker');",
                )
                .unwrap();
            {
                let tx = connection.transaction().unwrap();
                super::migrate_federation_tasks(&tx).unwrap();
                super::migrate_federation_task_commands(&tx).unwrap();
                super::migrate_local_apiary_task_executions(&tx).unwrap();
                super::migrate_local_apiary_task_lifecycle_intents(&tx).unwrap();
                tx.execute_batch(
                    "INSERT INTO apiary_tasks VALUES('task','apiary','swarm','Keep me','','low','review',NULL,NULL,1,1,1);
                     INSERT INTO apiary_task_events VALUES('apiary',1,'task',1,'exact snapshot',1);
                     INSERT INTO local_apiary_task_commands VALUES('command','apiary','task',1,'transition','review','exact command','queued',3,4,'exact receipt',1,4);
                     INSERT INTO local_apiary_task_executions VALUES('task','local','worker',1);
                     INSERT INTO local_apiary_task_lifecycle_intents VALUES('task','review',4);
                     PRAGMA user_version = 166;",
                ).unwrap();
                tx.commit().unwrap();
            }
            if fail {
                connection
                    .execute_batch(
                        "CREATE TABLE local_apiary_task_commands_v167(injected INTEGER);",
                    )
                    .unwrap();
            }
            {
                let tx = connection.transaction().unwrap();
                let result = super::migrate_complete_lifecycle_states(&tx);
                if fail {
                    assert!(result.is_err());
                } else {
                    result.unwrap();
                    tx.commit().unwrap();
                }
            }
            let version: i64 = connection
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
            assert_eq!(version, if fail { 166 } else { 167 });
            let row: (String, String, i64) = connection.query_row(
                "SELECT command_json,receipt_json,attempt_count FROM local_apiary_task_commands",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).unwrap();
            assert_eq!(row, ("exact command".into(), "exact receipt".into(), 3));
            let events: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM apiary_task_events WHERE task_id='task'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(events, 1);
            let violations: i64 = connection
                .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(violations, 0);
            connection
                .pragma_update(None, "foreign_keys", "ON")
                .unwrap();
            for target in ["abandoned", "awaiting_release"] {
                let update = connection.execute(
                    "UPDATE local_apiary_task_commands SET target_state=?1",
                    [target],
                );
                assert_eq!(update.is_ok(), !fail);
                let update = connection.execute("UPDATE apiary_tasks SET state=?1", [target]);
                assert_eq!(update.is_ok(), !fail);
                let update = connection.execute(
                    "UPDATE local_apiary_task_lifecycle_intents SET desired_state=?1",
                    [target],
                );
                assert_eq!(update.is_ok(), !fail);
            }
        }
    }

    #[test]
    fn member_claim_is_durable_idempotent_and_projects_keeper_event() {
        let now = 100_000;
        let (keeper, member, acceptance) = joined_member(now);
        let task = keeper
            .create_apiary_task("Coordinate release", "", TaskPriority::Normal, now + 10)
            .expect("task");
        let first_page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 11)
            .expect("page");
        member
            .apply_federation_task_page(&first_page, now + 11)
            .expect("projection");

        let queued = member
            .queue_federation_task_claim(task.id, now + 12)
            .expect("queue");
        assert_eq!(queued.state, FederationTaskOutboxState::Queued);
        assert_eq!(
            member.federation_task_outbox_status().unwrap().queued_count,
            1
        );
        member
            .record_federation_task_command_attempt(queued.command.id, now + 13)
            .expect("attempt");
        let receipt = keeper
            .apply_federation_task_command(&acceptance.node_credential, &queued.command, now + 14)
            .expect("apply");
        assert_eq!(receipt.outcome, FederationTaskCommandOutcome::Applied);
        assert_eq!(receipt.task_revision, Some(2));
        assert_eq!(
            keeper
                .apply_federation_task_command(
                    &acceptance.node_credential,
                    &queued.command,
                    now + 15,
                )
                .expect("exact retry"),
            receipt
        );
        member
            .apply_federation_task_command_receipt(&receipt, now + 15)
            .expect("receipt");
        let next_page = keeper
            .federation_task_page(
                &acceptance.node_credential,
                first_page.next_cursor,
                now + 16,
            )
            .expect("next page");
        member
            .apply_federation_task_page(&next_page, now + 16)
            .expect("apply event");
        let projected = member.list_local_apiary_tasks().expect("tasks");
        assert_eq!(
            projected[0].home_hive_id,
            Some(acceptance.receipt.payload.member_hive_id)
        );
        assert_eq!(projected[0].revision, 2);
        assert_eq!(
            member.federation_task_outbox_status().unwrap().queued_count,
            0
        );
    }

    #[test]
    fn keeper_routes_shared_work_to_one_active_member_hive_without_private_worker_data() {
        let now = 150_000;
        let (keeper, member, acceptance) = joined_member(now);
        let target_hive = acceptance.receipt.payload.member_hive_id;
        let target_node = acceptance.receipt.payload.member_node_id;
        let task = keeper
            .create_apiary_task_for_hive(
                "Prepare the Member release",
                "The receiving Queen decides which private worker should handle it.",
                TaskPriority::High,
                Some(target_hive),
                now + 10,
            )
            .expect("routed task");
        assert_eq!(task.home_hive_id, Some(target_hive));
        assert_eq!(task.home_node_id, Some(target_node));

        let page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 11)
            .expect("page");
        member
            .apply_federation_task_page(&page, now + 11)
            .expect("projection");
        let projected = member.list_local_apiary_tasks().expect("tasks");
        assert_eq!(projected[0].home_hive_id, Some(target_hive));
        assert_eq!(projected[0].title, "Prepare the Member release");
        assert!(
            member
                .queue_federation_task_transition(projected[0].id, TaskState::Active, now + 12)
                .is_ok()
        );

        assert!(matches!(
            keeper.create_apiary_task_for_hive(
                "Unknown destination",
                "",
                TaskPriority::Normal,
                Some(HiveId::new()),
                now + 13,
            ),
            Err(TaskStoreError::InvalidFederationTask)
        ));
    }

    #[test]
    fn member_materializes_owned_keeper_work_once_for_one_private_worker() {
        let now = 175_000;
        let (keeper, member, acceptance) = joined_member(now);
        let worker = member
            .create_worker(
                "Clover",
                ProviderKind::ClaudeCode,
                "/projects/clover",
                false,
                1,
            )
            .expect("worker");
        let shared = keeper
            .create_apiary_task_for_hive(
                "Prepare the shared release",
                "Verify the Member-owned outcome.",
                TaskPriority::High,
                Some(acceptance.receipt.payload.member_hive_id),
                now + 10,
            )
            .expect("routed task");
        let page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 11)
            .expect("page");
        member
            .apply_federation_task_page(&page, now + 11)
            .expect("projection");

        let first = member
            .materialize_local_apiary_task_execution(shared.id, worker.id, now + 12)
            .expect("execution");
        let retry = member
            .materialize_local_apiary_task_execution(shared.id, WorkerId::new(), now + 13)
            .expect("idempotent retry");
        assert_eq!(retry, first);
        assert_eq!(first.worker_id, worker.id);
        assert_eq!(first.state, TaskState::Ready);

        let tasks = member.list_tasks().expect("local tasks");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, first.local_task_id);
        assert_eq!(tasks[0].title, "Prepare the shared release");
        assert_eq!(tasks[0].workspace, "/projects/clover");
        assert_eq!(tasks[0].assigned_worker_id, Some(worker.id));
        assert_eq!(
            member.list_local_apiary_task_executions().expect("links"),
            vec![first]
        );
        assert!(matches!(
            member.queue_federation_task_transition(shared.id, TaskState::Active, now + 14),
            Err(TaskStoreError::InvalidFederationTask)
        ));
    }

    #[test]
    #[allow(clippy::too_many_lines)] // The end-to-end phase proof keeps every persisted receipt and projection boundary explicit.
    fn local_worker_progress_serializes_one_keeper_transition_at_a_time() {
        let now = 180_000;
        let (keeper, member, acceptance) = joined_member(now);
        let worker = member
            .create_worker(
                "Clover",
                ProviderKind::ClaudeCode,
                "/projects/clover",
                false,
                1,
            )
            .expect("worker");
        let shared = keeper
            .create_apiary_task_for_hive(
                "Prepare the shared release",
                "Worker progress must survive an offline Keeper.",
                TaskPriority::Normal,
                Some(acceptance.receipt.payload.member_hive_id),
                now + 10,
            )
            .expect("routed task");
        let first_page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 11)
            .expect("page");
        member
            .apply_federation_task_page(&first_page, now + 11)
            .expect("projection");
        let execution = member
            .materialize_local_apiary_task_execution(shared.id, worker.id, now + 12)
            .expect("execution");

        member
            .transition_task(execution.local_task_id, TaskState::Active)
            .expect("active locally");
        member
            .transition_task(execution.local_task_id, TaskState::Review)
            .expect("review locally");
        assert_eq!(
            member
                .prepare_local_apiary_task_lifecycle_commands(now + 13)
                .expect("stage active"),
            1
        );
        assert_eq!(
            member
                .prepare_local_apiary_task_lifecycle_commands(now + 14)
                .expect("no duplicate"),
            0
        );
        let active = member
            .pending_federation_task_commands(20)
            .expect("active command");
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].command.target_state, Some(TaskState::Active));
        let active_receipt = keeper
            .apply_federation_task_command(
                &acceptance.node_credential,
                &active[0].command,
                now + 15,
            )
            .expect("apply active");
        member
            .apply_federation_task_command_receipt(&active_receipt, now + 15)
            .expect("active receipt");
        assert_eq!(
            member
                .prepare_local_apiary_task_lifecycle_commands(now + 16)
                .expect("wait for event"),
            0
        );

        let active_page = keeper
            .federation_task_page(
                &acceptance.node_credential,
                first_page.next_cursor,
                now + 17,
            )
            .expect("active page");
        member
            .apply_federation_task_page(&active_page, now + 17)
            .expect("active projection");
        assert_eq!(
            member
                .prepare_local_apiary_task_lifecycle_commands(now + 18)
                .expect("stage review"),
            1
        );
        let review = member
            .pending_federation_task_commands(20)
            .expect("review command");
        assert_eq!(review.len(), 1);
        assert_eq!(review[0].command.target_state, Some(TaskState::Review));
        assert_eq!(review[0].command.expected_revision, 2);
        let review_receipt = keeper
            .apply_federation_task_command(
                &acceptance.node_credential,
                &review[0].command,
                now + 19,
            )
            .expect("apply review");
        member
            .apply_federation_task_command_receipt(&review_receipt, now + 19)
            .expect("review receipt");
        let review_page = keeper
            .federation_task_page(
                &acceptance.node_credential,
                active_page.next_cursor,
                now + 20,
            )
            .expect("review page");
        member
            .apply_federation_task_page(&review_page, now + 20)
            .expect("review projection");
        assert_eq!(
            member
                .prepare_local_apiary_task_lifecycle_commands(now + 21)
                .expect("converged"),
            0
        );
        assert_eq!(
            member.list_local_apiary_tasks().unwrap()[0].state,
            TaskState::Review
        );
        assert_eq!(
            member.list_local_apiary_task_executions().unwrap()[0].state,
            TaskState::Review
        );
    }

    /// Keeper gives a claim back when it has read Ready for 30 minutes, since
    /// nobody started it. Work set aside was started, and another Hive must not
    /// be handed it half built (ADR 0270).
    #[test]
    fn work_set_aside_keeps_its_claim_on_the_shared_ledger() {
        let now = 190_000;
        let (keeper, member, acceptance) = joined_member(now);
        let worker = member
            .create_worker(
                "Clover",
                ProviderKind::ClaudeCode,
                "/projects/clover",
                false,
                1,
            )
            .unwrap();
        let shared = keeper
            .create_apiary_task_for_hive(
                "Prepare the shared release",
                "Verify the outcome.",
                TaskPriority::Normal,
                Some(acceptance.receipt.payload.member_hive_id),
                now + 10,
            )
            .unwrap();
        let mut cursor = 0;
        let mut read_the_ledger = |at: i64| {
            let page = keeper
                .federation_task_page(&acceptance.node_credential, cursor, at)
                .unwrap();
            cursor = page.next_cursor;
            member.apply_federation_task_page(&page, at).unwrap();
            member.list_local_apiary_tasks().unwrap()[0].clone()
        };
        read_the_ledger(now + 11);
        let local = member
            .materialize_local_apiary_task_execution(shared.id, worker.id, now + 12)
            .unwrap()
            .local_task_id;

        // Set aside before Keeper has heard of the start: the start still goes.
        member.transition_task(local, TaskState::Active).unwrap();
        member
            .transition_task_with_note(local, TaskState::Ready, "A reload goes first.")
            .unwrap();
        let staged = member
            .prepare_local_apiary_task_lifecycle_commands(now + 13)
            .unwrap();
        assert_eq!(staged, 1);
        let sent = member.pending_federation_task_commands(20).unwrap();
        assert_eq!(sent[0].command.target_state, Some(TaskState::Active));
        let receipt = keeper
            .apply_federation_task_command(&acceptance.node_credential, &sent[0].command, now + 14)
            .unwrap();
        member
            .apply_federation_task_command_receipt(&receipt, now + 14)
            .unwrap();
        assert_eq!(read_the_ledger(now + 15).state, TaskState::Active);

        let later = now + 2 * UNSTARTED_CLAIM_SECONDS;
        let staged = member
            .prepare_local_apiary_task_lifecycle_commands(later)
            .unwrap();
        assert_eq!(staged, 0, "nothing more is said while it is set aside");
        assert_eq!(keeper.reclaim_unstarted_apiary_claims(later).unwrap(), 0);
        let held = read_the_ledger(later + 1);
        assert_eq!(held.state, TaskState::Active);
        assert_eq!(held.home_hive_id, shared.home_hive_id);
        assert_eq!(member.get_task(local).unwrap().state, TaskState::Ready);
    }

    #[test]
    fn competing_stale_claim_receives_durable_conflict() {
        let now = 200_000;
        let (keeper, member, acceptance) = joined_member(now);
        let task = keeper
            .create_apiary_task("One owner", "", TaskPriority::High, now + 10)
            .expect("task");
        let page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 11)
            .expect("page");
        member
            .apply_federation_task_page(&page, now + 11)
            .expect("projection");
        let queued = member
            .queue_federation_task_claim(task.id, now + 12)
            .expect("queue");
        let first = keeper
            .apply_federation_task_command(&acceptance.node_credential, &queued.command, now + 13)
            .expect("first");
        assert_eq!(first.outcome, FederationTaskCommandOutcome::Applied);
        let mut stale = queued.command.clone();
        stale.id = FederationTaskCommandId::new();
        let conflict = keeper
            .apply_federation_task_command(&acceptance.node_credential, &stale, now + 14)
            .expect("conflict receipt");
        assert_eq!(conflict.outcome, FederationTaskCommandOutcome::Conflict);
        member
            .apply_federation_task_command_receipt(&conflict, now + 15)
            .expect_err("foreign command cannot enter local outbox");
    }

    /// ⚠️ THE SOA CASE, SHRUNK TO THREE LINKS. B1b -> D -> E is the shape of the
    /// six-task chain the ticket names, whose prerequisite links ARE the
    /// migration ordering. Moving the set must carry that ordering up, rewritten
    /// to Apiary ids, or the move has relocated the work and lost the only
    /// record of what has to happen first.
    #[test]
    fn a_whole_chain_relocates_with_its_ordering_rewritten_to_apiary_ids() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let actor = TaskActivityActor::operator();
        let b1b = keeper.create_task("B1b", "/rcg-platform").expect("b1b");
        let d = keeper.create_task("D", "/rcg-platform").expect("d");
        let e = keeper.create_task("E", "/rcg-platform").expect("e");
        for waiting in [d.id, e.id] {
            keeper
                .transition_task(waiting, TaskState::Ready)
                .expect("ready");
            keeper
                .transition_task(waiting, TaskState::Blocked)
                .expect("blocked");
        }
        keeper
            .add_task_prerequisite(d.id, b1b.id, "D waits for B1b", &actor, now)
            .expect("d<-b1b");
        keeper
            .add_task_prerequisite(e.id, d.id, "E waits for D", &actor, now)
            .expect("e<-d");

        let moved = keeper
            .relocate_local_tasks_to_apiary(&[b1b.id, d.id, e.id], now)
            .expect("relocate the whole chain");

        assert_eq!(moved.len(), 3);
        let shared_b1b = moved[0].id;
        let shared_d = moved[1].id;
        let shared_e = moved[2].id;
        assert_eq!(
            keeper.apiary_task_prerequisites(shared_d).expect("d"),
            vec![shared_b1b],
            "the ordering must survive, pointing at the APIARY id"
        );
        assert_eq!(
            keeper.apiary_task_prerequisites(shared_e).expect("e"),
            vec![shared_d]
        );
        assert!(
            keeper
                .apiary_task_prerequisites(shared_b1b)
                .expect("b1b")
                .is_empty(),
            "the head of the chain waits for nothing"
        );
    }

    /// ⚠️ THE GUARD THIS WHOLE CALL EXISTS FOR. Moving D without B1b would drop
    /// "D waits for B1b" silently: the edge cannot be written Apiary-side (B1b
    /// has no Apiary id) and leaving it Hive-side describes an ordering between
    /// a task that moved and one that did not. Refusing is the only honest
    /// outcome, and it must write NOTHING — a partially applied split is worse
    /// than the split itself.
    #[test]
    fn relocating_part_of_a_chain_is_refused_and_writes_nothing() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let actor = TaskActivityActor::operator();
        let b1b = keeper.create_task("B1b", "/rcg-platform").expect("b1b");
        let d = keeper.create_task("D", "/rcg-platform").expect("d");
        keeper
            .transition_task(d.id, TaskState::Ready)
            .expect("ready");
        keeper
            .transition_task(d.id, TaskState::Blocked)
            .expect("blocked");
        keeper
            .add_task_prerequisite(d.id, b1b.id, "D waits for B1b", &actor, now)
            .expect("edge");

        let refused = keeper.relocate_local_tasks_to_apiary(&[d.id], now);

        assert!(matches!(
            refused,
            Err(TaskStoreError::ApiaryRelocationWouldSplitChain)
        ));
        assert!(
            keeper
                .relocated_apiary_task_for_local_task(d.id)
                .expect("lookup")
                .is_none(),
            "a refused bulk move must leave NOTHING behind, not even the task it got to first"
        );
        assert!(
            keeper
                .relocated_apiary_task_for_local_task(b1b.id)
                .expect("lookup")
                .is_none()
        );
    }

    /// The other direction of the same split: the task left behind is the one
    /// depending on a task that moved. Both ends matter, and an implementation
    /// that only checked `task_id` would pass the test above and fail here.
    #[test]
    fn leaving_behind_a_task_that_depends_on_a_moved_one_is_also_refused() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let actor = TaskActivityActor::operator();
        let b1b = keeper.create_task("B1b", "/rcg-platform").expect("b1b");
        let d = keeper.create_task("D", "/rcg-platform").expect("d");
        keeper
            .transition_task(d.id, TaskState::Ready)
            .expect("ready");
        keeper
            .transition_task(d.id, TaskState::Blocked)
            .expect("blocked");
        keeper
            .add_task_prerequisite(d.id, b1b.id, "D waits for B1b", &actor, now)
            .expect("edge");

        let refused = keeper.relocate_local_tasks_to_apiary(&[b1b.id], now);

        assert!(matches!(
            refused,
            Err(TaskStoreError::ApiaryRelocationWouldSplitChain)
        ));
        assert!(
            keeper
                .relocated_apiary_task_for_local_task(b1b.id)
                .expect("lookup")
                .is_none()
        );
    }

    /// An unchained set is the ordinary bulk case and must not be held hostage
    /// to the closure rule.
    #[test]
    fn tasks_with_no_chain_relocate_together_without_complaint() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let first = keeper.create_task("One", "/rcg-platform").expect("one");
        let second = keeper.create_task("Two", "/rcg-public-web").expect("two");

        let moved = keeper
            .relocate_local_tasks_to_apiary(&[first.id, second.id], now)
            .expect("relocate");

        assert_eq!(moved.len(), 2);
        assert!(
            keeper
                .apiary_task_prerequisites(moved[0].id)
                .expect("read")
                .is_empty()
        );
    }

    /// ⚠️ THE 474 CASE. Of 530 live rcg-* tasks on this Hive, 474 are COMPLETED.
    /// `insert_apiary_task_for_hive` hardcoded `TaskState::Ready` for every
    /// caller — correct for newly created shared work, catastrophic for a move:
    /// relocating under that signature would have republished 474 finished
    /// tasks as available work in front of every member Hive. State travels.
    #[test]
    fn a_relocated_task_keeps_its_state_instead_of_coming_back_as_ready() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let local = keeper
            .create_task("An rcg task that is already done", "/rcg-platform")
            .expect("local");
        keeper
            .transition_task(local.id, TaskState::Ready)
            .expect("ready");
        keeper
            .transition_task(local.id, TaskState::Active)
            .expect("active");
        keeper
            .transition_task(local.id, TaskState::Review)
            .expect("review");
        keeper
            .transition_task(local.id, TaskState::Completed)
            .expect("completed");

        let shared = keeper
            .relocate_local_task_to_apiary(local.id, now)
            .expect("relocate");

        assert_eq!(
            shared.state,
            TaskState::Completed,
            "a finished task must not be republished as available work"
        );
        assert_eq!(shared.title, "An rcg task that is already done");
        // ⚠️ AND ON THE KEEPER'S OWN BOARD, which reads the row. The returned
        // task and the feed were right while the row said 'ready', and this
        // test read only the returned task.
        let listed = keeper
            .list_visible_apiary_tasks()
            .expect("list")
            .into_iter()
            .find(|task| task.id == shared.id)
            .expect("listed");
        assert_eq!(listed.state, TaskState::Completed);
    }

    /// The ticket forbids recreate-and-retire because it orphans the record.
    /// The local task therefore survives the move, and the origin row is how a
    /// reader gets back to it — including to its workspace, which is how
    /// rcg-ness outlives a move that `ApiaryTask` deliberately cannot carry.
    #[test]
    fn relocation_keeps_the_local_record_and_can_find_its_way_back() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let local = keeper
            .create_task("Relocate me", "/rcg-member-services")
            .expect("local");

        let shared = keeper
            .relocate_local_task_to_apiary(local.id, now)
            .expect("relocate");

        let still_here = keeper
            .get_task(local.id)
            .expect("local task still readable");
        assert_eq!(
            still_here.workspace, "/rcg-member-services",
            "the local record must survive so its workspace, history and evidence stay reachable"
        );
        assert_eq!(
            keeper
                .relocated_apiary_task_for_local_task(local.id)
                .expect("lookup")
                .map(|found| found.id),
            Some(shared.id),
            "and the origin link must lead back from the local task to the shared one"
        );
    }

    /// A bulk move retries. Minting a second shared task for the same local one
    /// would put the same work on the board twice with no way to tell which is
    /// real, so the second call returns the first result.
    /// Materializes shared work locally and records the evidence this Hive's
    /// own gates require, returning the local execution.
    ///
    /// Deployments are deliberately not recorded: the local gate refuses
    /// deployment evidence before the work reaches review, and that ordering is
    /// a different rule from the one under test. They travel the same way.
    fn materialize_with_commits(
        member: &TaskStore,
        apiary_task_id: ApiaryTaskId,
        now: i64,
    ) -> swarm_domain::LocalApiaryTaskExecution {
        let worker = member
            .create_worker(
                "Platform",
                swarm_domain::ProviderKind::ClaudeCode,
                "/workspace",
                false,
                0,
            )
            .unwrap();
        let local = member
            .materialize_local_apiary_task_execution(apiary_task_id, worker.id, now)
            .unwrap();
        member
            .record_task_commits(
                local.local_task_id,
                "/workspace",
                swarm_domain::CommitRepositoryState::Read,
                &[swarm_domain::TaskCommit {
                    sha: "abc1234".to_owned(),
                    verdict: swarm_domain::CommitVerdict::Present,
                    subject: "the fix".to_owned(),
                    changed_paths: vec!["src/lib.rs".to_owned()],
                    found_in: None,
                    on_default_branch: Some(true),
                }],
                now + 1,
            )
            .unwrap();
        local
    }

    /// ⚠️ A CLOSURE WITHOUT ITS EVIDENCE IS AN ASSERTION, and a dependent Hive
    /// somewhere else resumes on it.
    ///
    /// The member closes and Keeper mirrors — chosen over Keeper-settles. The
    /// design depends on the evidence travelling too: the task that chose it
    /// named the residual risk plainly, that one Hive's closure unblocks
    /// dependents with no second check, so a wrong no-deployment claim
    /// propagates. Mirroring makes that RECOVERABLE rather than impossible, and
    /// only if the evidence actually reaches the other Hive.
    #[test]
    fn a_closure_carries_its_evidence_to_every_other_hive() {
        let now = 900_000;
        let (keeper, member, acceptance) = joined_member(now);
        let (watcher, watcher_acceptance) = second_member(&keeper, now + 100);
        let task = keeper
            .create_apiary_task("Shared work", "", TaskPriority::Normal, now + 110)
            .unwrap();

        // The member claims it, materializes it locally, and does the work.
        let page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 111)
            .unwrap();
        member.apply_federation_task_page(&page, now + 111).unwrap();
        let claim = member
            .queue_federation_task_claim(task.id, now + 112)
            .unwrap();
        let claim_receipt = keeper
            .apply_federation_task_command(&acceptance.node_credential, &claim.command, now + 113)
            .unwrap();
        // The outbox has to settle before the member may materialize: an
        // unsettled command means it does not yet know it holds the work.
        member
            .apply_federation_task_command_receipt(&claim_receipt, now + 113)
            .unwrap();
        let page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 114)
            .unwrap();
        member.apply_federation_task_page(&page, now + 114).unwrap();
        let local = materialize_with_commits(&member, task.id, now + 115);

        // ⚠️ THE REAL CLOSURE PATH. Once the work is materialized locally, the
        // shared task's lifecycle MIRRORS the local one — a member does not
        // move shared work directly any more, which is the design that makes
        // "the member closes, Keeper mirrors" true rather than parallel.
        let mut at = now + 120;
        for target in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            member.transition_task(local.local_task_id, target).unwrap();
            // Returns how many it staged; the commands themselves come off the
            // outbox.
            member
                .prepare_local_apiary_task_lifecycle_commands(at)
                .unwrap();
            for entry in member
                .list_federation_task_outbox()
                .unwrap()
                .into_iter()
                .filter(|entry| entry.state == FederationTaskOutboxState::Queued)
            {
                if entry.command.target_state == Some(TaskState::Completed) {
                    let carried = entry.command.closure.as_ref().expect("closure evidence");
                    assert_eq!(carried.commits, vec!["abc1234".to_owned()]);
                } else {
                    assert!(
                        entry.command.closure.is_none(),
                        "only a closure carries evidence; an ordinary move is not one"
                    );
                }
                let receipt = keeper
                    .apply_federation_task_command(
                        &acceptance.node_credential,
                        &entry.command,
                        at + 1,
                    )
                    .unwrap();
                member
                    .apply_federation_task_command_receipt(&receipt, at + 1)
                    .unwrap();
            }
            let page = keeper
                .federation_task_page(&acceptance.node_credential, 0, at + 2)
                .unwrap();
            member.apply_federation_task_page(&page, at + 2).unwrap();
            at += 10;
        }

        // ⚠️ AND A HIVE THAT DID NONE OF THE WORK CAN INSPECT IT.
        let page = keeper
            .federation_task_page(&watcher_acceptance.node_credential, 0, now + 130)
            .unwrap();
        watcher
            .apply_federation_task_page(&page, now + 130)
            .unwrap();
        let seen = watcher
            .list_visible_apiary_tasks()
            .unwrap()
            .into_iter()
            .find(|held| held.id == task.id)
            .expect("the other Hive sees the shared task");
        assert_eq!(seen.state, TaskState::Completed);
        let evidence = seen
            .closure_evidence
            .expect("a closure a dependent Hive cannot inspect is an assertion");
        assert_eq!(evidence.commits, vec!["abc1234".to_owned()]);
        assert!(evidence.deployments.is_empty());
        assert_eq!(evidence.no_deployment_reason, None);
    }

    /// ⚠️ UNRESERVED SHARED WORK IS READ ONLY — the operator's decision of
    /// 2026-09-21, and Keeper is where it is enforced rather than trusted.
    ///
    /// A Hive must reserve an apiary task before changing anything about it.
    /// Reservation is the moment a Hive takes responsibility for the work, so
    /// it is the natural line; without it two Hives could edit one shared
    /// ticket with no serialization between them.
    ///
    /// ⚠️ THE MEMBER'S OWN REFUSAL IS NOT THE ONE THAT COUNTS. A member's local
    /// guard can be bypassed by anything that can post a command, so this tests
    /// the KEEPER's answer to a command it did not expect — which is the only
    /// refusal a second Hive cannot route around.
    #[test]
    fn a_hive_cannot_change_shared_work_it_has_not_reserved() {
        let now = 900_000;
        let (keeper, first, first_acceptance) = joined_member(now);
        let (_second, second_acceptance) = second_member(&keeper, now + 100);
        let task = keeper
            .create_apiary_task("Shared work", "", TaskPriority::Normal, now + 110)
            .unwrap();
        let page = keeper
            .federation_task_page(&first_acceptance.node_credential, 0, now + 111)
            .unwrap();
        first.apply_federation_task_page(&page, now + 111).unwrap();

        // ⚠️ NOBODY HAS RESERVED IT YET, and an unreserved task is nobody's to
        // move.
        let unreserved = FederationTaskCommand {
            id: FederationTaskCommandId::new(),
            apiary_id: task.apiary_id,
            task_id: task.id,
            expected_revision: task.revision,
            kind: FederationTaskCommandKind::Transition,
            target_state: Some(TaskState::Active),
            filing: None,
            closure: None,
            wait: None,
            created_at: now + 112,
        };
        assert_eq!(
            keeper
                .apply_federation_task_command(
                    &second_acceptance.node_credential,
                    &unreserved,
                    now + 113
                )
                .unwrap()
                .outcome,
            FederationTaskCommandOutcome::Conflict,
            "changing work nobody reserved is refused"
        );

        // The first Hive reserves it properly.
        let claim = first
            .queue_federation_task_claim(task.id, now + 114)
            .unwrap();
        assert_eq!(
            keeper
                .apply_federation_task_command(
                    &first_acceptance.node_credential,
                    &claim.command,
                    now + 115
                )
                .unwrap()
                .outcome,
            FederationTaskCommandOutcome::Applied
        );

        // ⚠️ AND THE OTHER HIVE STILL CANNOT MOVE IT, which is the half that
        // matters: reservation is what serializes two Hives on one ticket.
        let poached = FederationTaskCommand {
            id: FederationTaskCommandId::new(),
            apiary_id: task.apiary_id,
            task_id: task.id,
            expected_revision: task.revision + 1,
            kind: FederationTaskCommandKind::Transition,
            target_state: Some(TaskState::Active),
            filing: None,
            closure: None,
            wait: None,
            created_at: now + 116,
        };
        assert_eq!(
            keeper
                .apply_federation_task_command(
                    &second_acceptance.node_credential,
                    &poached,
                    now + 117
                )
                .unwrap()
                .outcome,
            FederationTaskCommandOutcome::Conflict,
            "somebody else's reservation is not a door"
        );
        assert_eq!(
            keeper
                .list_visible_apiary_tasks()
                .unwrap()
                .into_iter()
                .find(|held| held.id == task.id)
                .unwrap()
                .state,
            TaskState::Ready,
            "and nothing about the task moved"
        );
    }

    /// ⚠️ A CLAIM WAS A PERMANENT HOLD. Claim set `home_node_id` and nothing ever
    /// cleared it, so a Hive that slept holding work held it forever — the
    /// exact thing this task's title says must never happen.
    ///
    /// The safety is that only work which never STARTED comes back. A Hive
    /// confirms its claim by moving the task into real work, and from then on
    /// the hold is durable: reclaiming active work would yank a task off a Hive
    /// mid-deploy, which is worse than the failure being fixed.
    #[test]
    fn a_claim_nobody_ever_started_returns_to_the_board_and_started_work_does_not() {
        let now = 900_000;
        let (keeper, member, acceptance) = joined_member(now);
        let slept_on = keeper
            .create_apiary_task("Claimed then slept on", "", TaskPriority::Normal, now + 10)
            .unwrap();
        let worked_on = keeper
            .create_apiary_task("Claimed and started", "", TaskPriority::Normal, now + 11)
            .unwrap();
        let page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 12)
            .unwrap();
        member.apply_federation_task_page(&page, now + 12).unwrap();

        for task in [slept_on.id, worked_on.id] {
            let claim = member.queue_federation_task_claim(task, now + 13).unwrap();
            let receipt = keeper
                .apply_federation_task_command(
                    &acceptance.node_credential,
                    &claim.command,
                    now + 14,
                )
                .unwrap();
            assert_eq!(receipt.outcome, FederationTaskCommandOutcome::Applied);
        }

        // One of them is actually started; the other is only claimed.
        let page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 15)
            .unwrap();
        member.apply_federation_task_page(&page, now + 15).unwrap();
        let start = member
            .queue_federation_task_transition(worked_on.id, TaskState::Active, now + 16)
            .unwrap();
        keeper
            .apply_federation_task_command(&acceptance.node_credential, &start.command, now + 17)
            .unwrap();

        // Nothing lapses while the window is open.
        assert_eq!(
            keeper.reclaim_unstarted_apiary_claims(now + 18).unwrap(),
            0,
            "a fresh claim is not stripped from a Hive doing nothing wrong"
        );

        let lapsed = now + 20 + UNSTARTED_CLAIM_SECONDS;
        assert_eq!(
            keeper.reclaim_unstarted_apiary_claims(lapsed).unwrap(),
            1,
            "only the claim nobody ever started comes back"
        );
        // Keeper's own table, not the member projection it does not keep.
        let board = keeper.list_visible_apiary_tasks().unwrap();
        let returned = board.iter().find(|task| task.id == slept_on.id).unwrap();
        let held = board.iter().find(|task| task.id == worked_on.id).unwrap();
        assert_eq!(
            returned.home_hive_id, None,
            "available to whoever can take it"
        );
        assert!(
            held.home_hive_id.is_some(),
            "started work stays with its Hive"
        );

        // ⚠️ THE RELEASE IS AN EVENT, or every other Hive still believes the
        // work is taken — the permanent hold again, distributed.
        let page = keeper
            .federation_task_page(&acceptance.node_credential, 0, lapsed + 1)
            .unwrap();
        member
            .apply_federation_task_page(&page, lapsed + 1)
            .unwrap();
        assert_eq!(
            member
                .list_visible_apiary_tasks()
                .unwrap()
                .into_iter()
                .find(|task| task.id == slept_on.id)
                .unwrap()
                .home_hive_id,
            None,
            "the member's own board learns the work is free again"
        );

        // And it is claimable again, which is the point of releasing it.
        let reclaim = member
            .queue_federation_task_claim(slept_on.id, lapsed + 2)
            .unwrap();
        assert_eq!(
            keeper
                .apply_federation_task_command(
                    &acceptance.node_credential,
                    &reclaim.command,
                    lapsed + 3
                )
                .unwrap()
                .outcome,
            FederationTaskCommandOutcome::Applied
        );
    }

    /// ⚠️ THE MOTIVATING FAILURE, FIXED AND PINNED. On 2026-09-20 a worker
    /// filed bfg-watchfaces work with the foreign workspace named correctly,
    /// and it landed as a draft on the FILING Hive's board — the Hive that owns
    /// that repository never learned of it. Cross-repo filing recorded the
    /// right facts in the wrong place.
    ///
    /// Keeper resolves the owner from the capability reports, so the filer does
    /// not choose a destination it could be wrong about.
    #[test]
    fn a_member_files_cross_hive_work_and_it_lands_on_the_hive_that_owns_the_repo() {
        let now = 900_000;
        let (keeper, filer, filer_acceptance) = joined_member(now);
        let (owner, owner_acceptance) = second_member(&keeper, now + 100);
        let repository = "git@github.com:rcg/bfg-watchfaces.git";

        // The owning Hive reports that it works in that repository.
        let report = owner
            .seal_local_hive_capability(
                &[swarm_domain::HiveCapabilityWorker {
                    name: "Watchfaces".to_owned(),
                    provider: swarm_domain::ProviderKind::ClaudeCode,
                    repository: Some(repository.to_owned()),
                    awake: false,
                }],
                false,
                "1.12.0",
                190,
                now + 110,
            )
            .unwrap();
        keeper
            .accept_hive_capability(&owner_acceptance.node_credential, &report, now + 111)
            .unwrap();

        // A worker on a DIFFERENT Hive files work for that repository.
        let filing = filer
            .queue_federation_task_filing(
                repository,
                "Watch face crashes on rotate",
                "Reported by an operator.",
                TaskPriority::High,
                now + 120,
            )
            .unwrap();
        let receipt = keeper
            .apply_federation_task_command(
                &filer_acceptance.node_credential,
                &filing.command,
                now + 121,
            )
            .unwrap();
        assert_eq!(receipt.outcome, FederationTaskCommandOutcome::Applied);

        // ⚠️ IT LANDED ON THE OWNER'S BOARD, not the filer's.
        let owner_hive = owner_acceptance.receipt.payload.member_hive_id;
        let page = keeper
            .federation_task_page(&owner_acceptance.node_credential, 0, now + 122)
            .unwrap();
        owner.apply_federation_task_page(&page, now + 122).unwrap();
        let shared = owner
            .list_visible_apiary_tasks()
            .unwrap()
            .into_iter()
            .find(|task| task.id == filing.command.task_id)
            .expect("the owning Hive can see the work filed for it");
        assert_eq!(shared.title, "Watch face crashes on rotate");
        assert_eq!(shared.home_hive_id, Some(owner_hive));
        assert_eq!(shared.priority, TaskPriority::High);

        // ⚠️ A RETRY IS IDEMPOTENT, because the filer minted the id before any
        // network I/O. A duplicate shared ticket would be its own quiet mess.
        let retry = keeper
            .apply_federation_task_command(
                &filer_acceptance.node_credential,
                &filing.command,
                now + 123,
            )
            .unwrap();
        assert_eq!(retry.outcome, FederationTaskCommandOutcome::Applied);
        assert_eq!(
            keeper
                .federation_task_page(&owner_acceptance.node_credential, 0, now + 124)
                .unwrap()
                .events
                .iter()
                .filter(|event| event.task.id == filing.command.task_id)
                .count(),
            1,
            "one filing, one ticket"
        );
    }

    /// ⚠️ A REPOSITORY NOBODY REPORTS IS REFUSED, NOT PARKED UNHOMED. An
    /// unhomed shared ticket is work on a board where no Hive can act on it —
    /// the same disappearance as the original bug, one level up. The member
    /// keeps it locally, where at least its own operator sees it.
    #[test]
    fn filing_for_a_repository_nobody_owns_is_refused_rather_than_stranded() {
        let now = 900_000;
        let (keeper, filer, acceptance) = joined_member(now);
        let filing = filer
            .queue_federation_task_filing(
                "git@github.com:rcg/nobody-has-this.git",
                "Work for a repo no Hive reports",
                "",
                TaskPriority::Normal,
                now + 120,
            )
            .unwrap();
        let receipt = keeper
            .apply_federation_task_command(&acceptance.node_credential, &filing.command, now + 121)
            .unwrap();
        assert_eq!(receipt.outcome, FederationTaskCommandOutcome::Rejected);
        assert_eq!(
            keeper
                .federation_task_page(&acceptance.node_credential, 0, now + 122)
                .unwrap()
                .events
                .len(),
            0,
            "nothing was put on a board nobody could act from"
        );
    }

    /// ⚠️ A DEPENDENCY NOBODY WILL EVER MEET UNBLOCKS RATHER THAN WAITS.
    ///
    /// Measured on this Hive 2026-09-20: two tasks whose state had stopped
    /// matching reality were the only live recovery obligations and forced
    /// EVERY Queen run to Incomplete for hours. Cross-Hive links are a better
    /// hidden way to manufacture exactly that, because a task blocked on
    /// another Hive's work looks correct right up until nobody is left to do it.
    #[test]
    fn a_prerequisite_nobody_can_meet_stops_blocking_and_is_owed_an_explanation() {
        let now = 900_000;
        let (keeper, member, acceptance) = joined_member(now);
        let member_hive = acceptance.receipt.payload.member_hive_id;
        let upstream = keeper
            .create_apiary_task_for_hive(
                "Ship the API",
                "The dependent needs this first.",
                TaskPriority::Normal,
                Some(member_hive),
                now + 10,
            )
            .unwrap();
        let dependent = keeper
            .create_apiary_task(
                "Wire the client",
                "Waits on the API.",
                TaskPriority::Normal,
                now + 11,
            )
            .unwrap();
        keeper
            .record_apiary_task_prerequisite(
                dependent.id,
                upstream.id,
                "The client cannot be wired before the API exists.",
                now + 12,
            )
            .unwrap();

        // While the upstream is live, the dependent is genuinely blocked.
        assert!(keeper.apiary_task_is_blocked(dependent.id).unwrap());
        assert!(keeper.orphaned_apiary_prerequisites().unwrap().is_empty());

        // The owning Hive gives the work up.
        let page = keeper
            .federation_task_page(&acceptance.node_credential, 0, now + 13)
            .unwrap();
        member.apply_federation_task_page(&page, now + 13).unwrap();
        let abandon = member
            .queue_federation_task_transition(upstream.id, TaskState::Abandoned, now + 14)
            .unwrap();
        keeper
            .apply_federation_task_command(&acceptance.node_credential, &abandon.command, now + 15)
            .unwrap();

        assert!(
            !keeper.apiary_task_is_blocked(dependent.id).unwrap(),
            "work waiting on abandoned work is stranded, not blocked"
        );
        let orphaned = keeper.orphaned_apiary_prerequisites().unwrap();
        assert_eq!(orphaned.len(), 1);
        assert_eq!(orphaned[0].task_id, dependent.id);
        assert_eq!(
            orphaned[0].standing,
            PrerequisiteStanding::Orphaned {
                cause: OrphanCause::UpstreamAbandoned
            }
        );
        assert_eq!(
            orphaned[0].reason, "The client cannot be wired before the API exists.",
            "the obligation carries WHY the ordering existed, not merely that it did"
        );
        assert_eq!(orphaned[0].upstream_home_hive_id, Some(member_hive));
    }

    /// ⚠️ A HIVE CANNOT WALK OUT ON OPEN SHARED WORK, which is why leaving is
    /// not a second way to strand a dependent.
    ///
    /// The task description assumed two ways an upstream vanishes — "its Hive
    /// leaves the Apiary, or the task is abandoned". Only the second is
    /// reachable: `keeper_departure_readiness` counts open apiary tasks homed
    /// to the departing Hive and refuses, so a Hive must finish or abandon its
    /// shared work first, and abandonment is already the case above.
    ///
    /// `OrphanCause::HomeHiveDeparted` is kept anyway, and this test is the
    /// record of why it currently cannot fire: the reader DERIVES standing from
    /// live membership, so if that gate is ever relaxed — or a membership is
    /// forced departed some other way — a stranded dependent is still freed
    /// rather than waiting for somebody to notice. It costs one EXISTS.
    #[test]
    fn a_hive_holding_open_shared_work_cannot_leave_and_so_cannot_strand_it() {
        let now = 900_000;
        let (keeper, _member, acceptance) = joined_member(now);
        let member_hive = acceptance.receipt.payload.member_hive_id;
        keeper
            .create_apiary_task_for_hive(
                "Ship the API",
                "Still open.",
                TaskPriority::Normal,
                Some(member_hive),
                now + 10,
            )
            .unwrap();

        assert!(
            matches!(
                keeper.depart_federation_member(&acceptance.node_credential, now + 20),
                Err(TaskStoreError::ApiaryDepartureNotReady)
            ),
            "leaving while holding open shared work is refused, so the work cannot be orphaned by departure"
        );
    }

    #[test]
    fn relocating_the_same_task_twice_does_not_mint_a_second_shared_task() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let local = keeper
            .create_task("Once only", "/rcg-platform")
            .expect("local");

        let first = keeper
            .relocate_local_task_to_apiary(local.id, now)
            .expect("first");
        let second = keeper
            .relocate_local_task_to_apiary(local.id, now + 5)
            .expect("second");

        assert_eq!(
            first.id, second.id,
            "a retry must not duplicate shared work"
        );
    }

    #[test]
    fn an_unknown_or_removed_local_task_cannot_be_relocated() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");

        assert!(
            keeper
                .relocate_local_task_to_apiary(TaskId::new(), now)
                .is_err(),
            "a task the Hive does not have cannot be lifted out of it"
        );
    }

    /// The SOA chain B1b -> D -> E -> F -> G -> H is the case this exists for:
    /// its prerequisite links ARE the migration ordering, and a relocation that
    /// dropped them would move the work and lose the only record of what has to
    /// happen first. Ordering must survive at the Apiary, where the Hive's
    /// `task_prerequisites` (both columns foreign keys to local `tasks`) cannot
    /// reach.
    #[test]
    fn a_relocated_chain_keeps_its_ordering_at_the_apiary() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let first = keeper
            .create_apiary_task("B1b", "", TaskPriority::Normal, now)
            .expect("first");
        let second = keeper
            .create_apiary_task("D", "", TaskPriority::Normal, now)
            .expect("second");

        keeper
            .record_apiary_task_prerequisite(second.id, first.id, "D waits for B1b", now)
            .expect("edge");

        assert_eq!(
            keeper.apiary_task_prerequisites(second.id).expect("read"),
            vec![first.id],
            "a relocated task must still say what it is waiting on"
        );
        assert!(
            keeper
                .apiary_task_prerequisites(first.id)
                .expect("read")
                .is_empty(),
            "the edge points one way only"
        );
    }

    /// ⚠️ THE GUARD THAT MATTERS. A half-relocated chain would write an edge to
    /// a LOCAL task id, which no other member can resolve — it reads as ordering
    /// being honoured when nothing honours it. A missing edge is a visible gap;
    /// a meaningless one is a lie, so this refuses rather than storing it.
    #[test]
    fn an_edge_to_something_that_is_not_an_apiary_task_is_refused() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let real = keeper
            .create_apiary_task("D", "", TaskPriority::Normal, now)
            .expect("real");
        let stranger = ApiaryTaskId::new();

        assert!(
            keeper
                .record_apiary_task_prerequisite(real.id, stranger, "waits for a ghost", now)
                .is_err(),
            "a prerequisite must not point at a task the Apiary does not have"
        );
        assert!(
            keeper
                .record_apiary_task_prerequisite(stranger, real.id, "a ghost waits", now)
                .is_err(),
            "and neither endpoint may be absent, not just the target"
        );
        assert!(
            keeper
                .apiary_task_prerequisites(real.id)
                .expect("read")
                .is_empty(),
            "a refused edge must not be stored"
        );
    }

    #[test]
    fn a_task_cannot_wait_for_itself_and_a_reason_is_required() {
        let now = 1_700_000_000;
        let keeper = TaskStore::in_memory().expect("keeper");
        keeper
            .create_apiary_for_local_hive("Garden", SharedWorkBackend::Jira, now)
            .expect("apiary");
        let task = keeper
            .create_apiary_task("D", "", TaskPriority::Normal, now)
            .expect("task");
        let other = keeper
            .create_apiary_task("E", "", TaskPriority::Normal, now)
            .expect("other");

        assert!(
            keeper
                .record_apiary_task_prerequisite(task.id, task.id, "itself", now)
                .is_err(),
            "a self-edge is a deadlock written down"
        );
        assert!(
            keeper
                .record_apiary_task_prerequisite(task.id, other.id, "   ", now)
                .is_err(),
            "an edge with no reason cannot be read later by whoever has to honour it"
        );
    }
}
