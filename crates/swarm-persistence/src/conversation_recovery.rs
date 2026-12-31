//! One current startup receipt per worker, owned by its immutable session binding.
use crate::{TaskStore, TaskStoreError, insert_control_room_event};
use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{
    ControlRoomEventKind, ConversationRecovery, ConversationRecoveryAttempt,
    ConversationRecoveryState, ProviderConversationId, ProviderSessionStartKind, WorkerSessionId,
};

pub(super) fn migrate(tx: &Transaction<'_>, version: i64) -> rusqlite::Result<()> {
    if version >= crate::CONVERSATION_RECOVERY_SCHEMA_VERSION {
        return Ok(());
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS worker_startup_context (
        worker_id TEXT PRIMARY KEY REFERENCES worker_profiles(id) ON DELETE CASCADE,
        session_id TEXT NOT NULL UNIQUE,
        selected_conversation TEXT,
        status TEXT NOT NULL CHECK(status IN ('pending','settled','canceled')),
        outcome TEXT CHECK(outcome IS NULL OR length(CAST(outcome AS BLOB)) <= 1024)
    );",
    )?;
    // Existing sessions have no trustworthy startup selection snapshot. Do not
    // manufacture one from today's pin during migration.
    tx.pragma_update(
        None,
        "user_version",
        crate::CONVERSATION_RECOVERY_SCHEMA_VERSION,
    )
}

pub(super) fn migrate_explicit_choice(tx: &Transaction<'_>, version: i64) -> rusqlite::Result<()> {
    if version >= crate::EXPLICIT_CONVERSATION_CHOICE_SCHEMA_VERSION {
        return Ok(());
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS worker_explicit_conversation_choices (
        worker_id TEXT PRIMARY KEY REFERENCES worker_profiles(id) ON DELETE CASCADE,
        provider TEXT NOT NULL, workspace TEXT NOT NULL, conversation TEXT NOT NULL
    );",
    )?;
    tx.pragma_update(
        None,
        "user_version",
        crate::EXPLICIT_CONVERSATION_CHOICE_SCHEMA_VERSION,
    )
}

pub(super) fn record_explicit_choice(
    tx: &Transaction<'_>,
    worker: &str,
    conversation: &str,
) -> rusqlite::Result<()> {
    tx.execute("INSERT INTO worker_explicit_conversation_choices(worker_id, provider, workspace, conversation)
        SELECT id, provider, workspace, ?2 FROM worker_profiles WHERE id = ?1
        ON CONFLICT(worker_id) DO UPDATE SET provider = excluded.provider,
            workspace = excluded.workspace, conversation = excluded.conversation",
        params![worker, conversation])?;
    Ok(())
}

impl TaskStore {
    /// Returns the current owner only while startup recovery may still advance.
    /// A manual choice, completed startup, archive or replacement cancels it.
    /// Engine evidence and the recovery attempt must be validated by the caller.
    /// # Errors
    /// Returns storage errors rather than authorizing recovery without evidence.
    pub fn pending_continuation_owner(
        &self,
        session: WorkerSessionId,
    ) -> Result<Option<swarm_domain::WorkerId>, TaskStoreError> {
        let owner: Option<String> = self.connection()?.query_row(
            "SELECT context.worker_id FROM worker_startup_context context
             JOIN worker_profiles worker ON worker.id = context.worker_id
             JOIN worker_sessions session ON session.worker_id = worker.id AND session.session_id = context.session_id
             WHERE context.session_id = ?1 AND context.status = 'pending'
               AND context.selection_suspended = 0 AND worker.archived_at IS NULL
               AND session.ended_at IS NULL AND worker.provider = 'claude_code'
               AND worker.provider_conversation_id IS context.selected_conversation",
            [session.to_string()], |row| row.get(0)).optional()?;
        owner
            .map(|owner| {
                owner
                    .parse()
                    .map_err(|_| TaskStoreError::IntegrityFailure("invalid recovery owner".into()))
            })
            .transpose()
    }

    /// Rebinds an engine-confirmed final successor without replaying assignments.
    /// The caller must authenticate the parent/successor relationship at the
    /// engine boundary. A changed choice, settled startup or replaced binding
    /// cannot be superseded by this delayed result.
    /// # Errors
    /// Returns storage errors; both bindings, the receipt and events roll back.
    pub fn reconcile_continuation_successor(
        &self,
        previous: WorkerSessionId,
        previous_attempt: ConversationRecoveryAttempt,
        successor: WorkerSessionId,
        successor_attempt: ConversationRecoveryAttempt,
    ) -> Result<bool, TaskStoreError> {
        if previous == successor
            || !matches!(
                previous_attempt.step,
                swarm_domain::ConversationRecoveryStep::Continue
            )
        {
            return Ok(false);
        }
        let Some(mut recovery) = ConversationRecovery::from_attempt(previous_attempt) else {
            return Ok(false);
        };
        recovery.observe(
            previous_attempt,
            swarm_domain::ConversationRecoveryEvidence::ContextUnavailable,
        );
        if recovery.state()
            != (ConversationRecoveryState::Attempt {
                attempt: successor_attempt,
            })
        {
            return Ok(false);
        }
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let worker: Option<String> = tx.query_row(
            "SELECT context.worker_id FROM worker_startup_context context
             JOIN worker_profiles worker ON worker.id = context.worker_id
             JOIN worker_sessions session ON session.worker_id = worker.id AND session.session_id = context.session_id
             WHERE context.session_id = ?1 AND context.status = 'pending'
               AND context.selection_suspended = 0 AND worker.archived_at IS NULL
               AND session.ended_at IS NULL AND worker.provider = 'claude_code'
               AND worker.provider_conversation_id IS context.selected_conversation",
            [previous.to_string()], |row| row.get(0)).optional()?;
        let Some(worker) = worker else {
            return Ok(false);
        };
        tx.execute("UPDATE worker_sessions SET ended_at = unixepoch(),
                    ended_reason = 'native continuation could not restore context', ended_by = 'swarm_recovery'
                    WHERE session_id = ?1 AND ended_at IS NULL", [previous.to_string()])?;
        crate::decisions::withdraw_command_requests_of_ended_session(&tx, previous)?;
        tx.execute(
            "INSERT INTO worker_sessions(session_id, worker_id) VALUES (?1, ?2)",
            params![successor.to_string(), worker],
        )?;
        tx.execute(
            "DELETE FROM worker_engagements WHERE session_id = ?1",
            [previous.to_string()],
        )?;
        // The host relaunched from the same settings file, so the successor
        // started on whatever model its parent did (ADR 0116).
        tx.execute(
            "UPDATE worker_model_launches SET session_id = ?2 WHERE session_id = ?1",
            params![previous.to_string(), successor.to_string()],
        )?;
        // And on whatever its parent carried of the settings read only at
        // start, so it is not taken for a session launched after a change
        // (ADR 0132).
        tx.execute(
            "UPDATE worker_launch_choices SET session_id = ?2 WHERE session_id = ?1",
            params![previous.to_string(), successor.to_string()],
        )?;
        tx.execute("UPDATE worker_startup_context SET session_id = ?2, status = 'pending',
                    outcome = NULL, selection_revision = 0, selection_suspended = 0 WHERE worker_id = ?1",
            params![worker, successor.to_string()])?;
        tx.execute(
            "UPDATE worker_profiles SET updated_at = unixepoch() WHERE id = ?1",
            [&worker],
        )?;
        // Existing assignment and delivery identities survive. Their normal
        // dead-session reconciliation may move an UNSENT briefing, but no new
        // task command, dispatch, or message is manufactured by this handoff.
        insert_control_room_event(&tx, ControlRoomEventKind::WorkersChanged)?;
        insert_control_room_event(&tx, ControlRoomEventKind::SessionsChanged)?;
        tx.commit()?;
        Ok(true)
    }

    /// Confirms that an ended parent and its successor belong to the same
    /// currently bound worker, permitting cleanup of the old engine entry after
    /// API interruption. It does not authorize stopping the successor.
    /// # Errors
    /// Returns storage errors instead of claiming the handoff was saved.
    pub fn continuation_successor_bound(
        &self,
        previous: WorkerSessionId,
        successor: WorkerSessionId,
    ) -> Result<bool, TaskStoreError> {
        Ok(self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM worker_sessions old
             JOIN worker_sessions current ON current.worker_id = old.worker_id
             JOIN worker_startup_context context ON context.worker_id = current.worker_id AND context.session_id = current.session_id
             WHERE old.session_id = ?1 AND old.ended_at IS NOT NULL
               AND current.session_id = ?2 AND current.ended_at IS NULL
               AND old.ended_by = 'swarm_recovery')",
            params![previous.to_string(), successor.to_string()], |row| row.get(0))?)
    }

    /// Confirms a committed paired revision, or a new binding's exact restored
    /// startup backed by a durable explicit choice. A manual fence is not a
    /// provider selection, even when it advanced the stored revision.
    /// # Errors
    /// Returns storage errors or rejects more than 256 candidates.
    pub fn confirmed_provider_selections(
        &self,
        candidates: &[(WorkerSessionId, swarm_domain::ProviderConversationSelection)],
    ) -> Result<
        std::collections::HashMap<WorkerSessionId, swarm_domain::ProviderConversationSelection>,
        TaskStoreError,
    > {
        if candidates.len() > 256 {
            return Err(TaskStoreError::IntegrityFailure(
                "selection projection limit exceeded".into(),
            ));
        }
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT EXISTS(SELECT 1 FROM worker_startup_context context
             JOIN worker_profiles worker ON worker.id = context.worker_id
             JOIN worker_sessions session ON session.worker_id = worker.id AND session.session_id = context.session_id
             WHERE context.session_id = ?1 AND context.selection_revision = ?2
               AND context.selection_suspended = 0 AND worker.provider_conversation_id = ?3
               AND worker.provider = 'claude_code' AND worker.archived_at IS NULL AND session.ended_at IS NULL)"
        )?;
        let mut confirmed = std::collections::HashMap::new();
        let mut inherited = connection.prepare(
            "SELECT context.outcome FROM worker_startup_context context
             JOIN worker_profiles worker ON worker.id = context.worker_id
             JOIN worker_sessions session ON session.worker_id = worker.id AND session.session_id = context.session_id
             JOIN worker_explicit_conversation_choices choice ON choice.worker_id = worker.id
             WHERE context.session_id = ?1 AND context.status = 'settled'
               AND context.selection_revision = 0 AND context.selection_suspended = 0
               AND worker.provider_conversation_id = ?2 AND context.selected_conversation = ?2
               AND choice.conversation = ?2 AND choice.provider = worker.provider AND choice.workspace = worker.workspace
               AND worker.provider = 'claude_code' AND worker.archived_at IS NULL AND session.ended_at IS NULL")?;
        for (session, selection) in candidates {
            let Ok(revision) = i64::try_from(selection.revision) else {
                continue;
            };
            if revision > 1
                && statement.query_row(
                    params![
                        session.to_string(),
                        revision,
                        selection.conversation.to_string()
                    ],
                    |row| row.get::<_, bool>(0),
                )?
            {
                confirmed.insert(*session, *selection);
            } else if revision == 1 {
                let payload: Option<String> = inherited
                    .query_row(
                        params![session.to_string(), selection.conversation.to_string()],
                        |row| row.get(0),
                    )
                    .optional()?;
                if let Some(payload) = payload {
                    let outcome: ConversationRecoveryState = serde_json::from_str(&payload)
                        .map_err(|_| {
                            TaskStoreError::IntegrityFailure(
                                "invalid stored recovery outcome".into(),
                            )
                        })?;
                    if outcome
                        == (ConversationRecoveryState::Restored {
                            conversation: selection.conversation,
                            via_continue: false,
                        })
                    {
                        confirmed.insert(*session, *selection);
                    }
                }
            }
        }
        Ok(confirmed)
    }

    /// Whether this current binding has a receipt that can order an operator fence.
    /// Older sessions without a startup receipt must retain manual-only selection.
    /// # Errors
    /// Returns storage errors rather than treating unavailable evidence as ready.
    pub fn provider_selection_fence_ready(
        &self,
        worker: swarm_domain::WorkerId,
        session: WorkerSessionId,
    ) -> Result<bool, TaskStoreError> {
        Ok(self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM worker_startup_context context
             JOIN worker_profiles worker ON worker.id = context.worker_id
             JOIN worker_sessions session ON session.worker_id = worker.id AND session.session_id = context.session_id
             WHERE context.worker_id = ?1 AND context.session_id = ?2
               AND worker.archived_at IS NULL AND session.ended_at IS NULL
               AND worker.provider = 'claude_code')",
            params![worker.to_string(), session.to_string()],
            |row| row.get(0),
        )?)
    }

    /// Applies only a newer paired interactive selection to its still-bound worker.
    /// Startup revision one cannot bypass recovery policy. Explicit unfenced
    /// choices suspend this consumer until a new binding or fenced choice.
    /// # Errors
    /// Returns errors for invalid revisions or persistence/event failures.
    pub fn reconcile_provider_selection(
        &self,
        session: WorkerSessionId,
        selection: swarm_domain::ProviderConversationSelection,
    ) -> Result<bool, TaskStoreError> {
        let revision = i64::try_from(selection.revision)
            .map_err(|_| TaskStoreError::IntegrityFailure("invalid selection revision".into()))?;
        if revision <= 1 {
            return Ok(false);
        }
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let worker: Option<String> = tx.query_row(
            "SELECT context.worker_id FROM worker_startup_context context
             JOIN worker_profiles worker ON worker.id = context.worker_id
             JOIN worker_sessions session ON session.worker_id = worker.id AND session.session_id = context.session_id
             WHERE context.session_id = ?1 AND context.selection_revision < ?2
               AND context.selection_suspended = 0 AND worker.archived_at IS NULL
               AND session.ended_at IS NULL AND worker.provider = 'claude_code'",
            params![session.to_string(), revision], |row| row.get(0)).optional()?;
        let Some(worker) = worker else {
            return Ok(false);
        };
        tx.execute("UPDATE worker_startup_context SET selection_revision = ?2,
                    status = CASE WHEN status = 'pending' THEN 'canceled' ELSE status END WHERE worker_id = ?1", params![worker, revision])?;
        tx.execute("UPDATE worker_profiles SET provider_conversation_id = ?2, updated_at = unixepoch() WHERE id = ?1", params![worker, selection.conversation.to_string()])?;
        record_explicit_choice(&tx, &worker, &selection.conversation.to_string())?;
        insert_control_room_event(&tx, ControlRoomEventKind::WorkersChanged)?;
        tx.commit()?;
        Ok(true)
    }

    /// Reads settled startup outcomes only for the requested still-bound sessions.
    /// This is a bounded projection, not a scan of historical worker activity.
    ///
    /// # Errors
    /// Returns an error for more than 256 sessions, corrupt outcomes or storage failure.
    pub fn provider_recovery_outcomes(
        &self,
        sessions: &[WorkerSessionId],
    ) -> Result<std::collections::HashMap<WorkerSessionId, ConversationRecoveryState>, TaskStoreError>
    {
        if sessions.len() > 256 {
            return Err(TaskStoreError::IntegrityFailure(
                "recovery projection limit exceeded".into(),
            ));
        }
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT context.outcome FROM worker_startup_context context
             JOIN worker_profiles worker ON worker.id = context.worker_id
             JOIN worker_sessions session ON session.worker_id = worker.id AND session.session_id = context.session_id
             WHERE context.session_id = ?1 AND context.status = 'settled'
               AND worker.archived_at IS NULL AND session.ended_at IS NULL")?;
        let mut outcomes = std::collections::HashMap::new();
        for session in sessions {
            let payload: Option<String> = statement
                .query_row([session.to_string()], |row| row.get(0))
                .optional()?;
            if let Some(payload) = payload {
                let outcome: ConversationRecoveryState =
                    serde_json::from_str(&payload).map_err(|_| {
                        TaskStoreError::IntegrityFailure("invalid stored recovery outcome".into())
                    })?;
                if matches!(outcome, ConversationRecoveryState::Attempt { .. }) {
                    return Err(TaskStoreError::IntegrityFailure(
                        "unsettled recovery outcome".into(),
                    ));
                }
                outcomes.insert(*session, outcome);
            }
        }
        Ok(outcomes)
    }

    /// Settles authenticated startup evidence against the current durable binding.
    /// Returns None for missing, canceled, obsolete, duplicate or invalid evidence.
    /// No task is replayed and no provider is changed by this transaction.
    ///
    /// # Errors
    /// Returns persistence errors; outcome, pin and activity roll back together.
    pub fn reconcile_provider_start(
        &self,
        session: WorkerSessionId,
        attempt: ConversationRecoveryAttempt,
        kind: ProviderSessionStartKind,
        conversation: ProviderConversationId,
    ) -> Result<Option<ConversationRecoveryState>, TaskStoreError> {
        let Some(mut recovery) = ConversationRecovery::from_attempt(attempt) else {
            return Ok(None);
        };
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let worker: Option<String> = tx.query_row(
            "SELECT context.worker_id FROM worker_startup_context context
             JOIN worker_profiles worker ON worker.id = context.worker_id
             JOIN worker_sessions session ON session.worker_id = worker.id AND session.session_id = context.session_id
             WHERE context.session_id = ?1 AND context.status = 'pending'
               AND worker.archived_at IS NULL AND session.ended_at IS NULL
               AND worker.provider = 'claude_code'
               AND worker.provider_conversation_id IS context.selected_conversation",
            [session.to_string()], |row| row.get(0)).optional()?;
        let Some(worker) = worker else {
            return Ok(None);
        };
        if !recovery.observe_provider_start(session, session, attempt, kind, conversation) {
            return Ok(None);
        }
        let outcome = recovery.state();
        let payload = serde_json::to_string(&outcome)
            .map_err(|_| TaskStoreError::IntegrityFailure("invalid recovery outcome".into()))?;
        tx.execute(
            "UPDATE worker_startup_context SET status = 'settled', outcome = ?2
                    WHERE worker_id = ?1",
            params![worker, payload],
        )?;
        if let ConversationRecoveryState::Restored { conversation, .. }
        | ConversationRecoveryState::Fresh { conversation } = outcome
        {
            tx.execute(
                "UPDATE worker_profiles SET provider_conversation_id = ?2, updated_at = unixepoch()
                        WHERE id = ?1",
                params![worker, conversation.to_string()],
            )?;
        }
        insert_control_room_event(&tx, ControlRoomEventKind::WorkersChanged)?;
        tx.commit()?;
        Ok(Some(outcome))
    }
}

pub(super) fn migrate_selection(tx: &Transaction<'_>, version: i64) -> rusqlite::Result<()> {
    if version >= crate::CONVERSATION_SELECTION_SCHEMA_VERSION {
        return Ok(());
    }
    let has_revision: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('worker_startup_context')
         WHERE name = 'selection_revision')",
        [],
        |row| row.get(0),
    )?;
    let has_suspended: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('worker_startup_context')
         WHERE name = 'selection_suspended')",
        [],
        |row| row.get(0),
    )?;
    if !has_revision {
        tx.execute_batch("ALTER TABLE worker_startup_context ADD COLUMN selection_revision INTEGER NOT NULL DEFAULT 0 CHECK(selection_revision >= 0);")?;
    }
    if !has_suspended {
        tx.execute_batch("ALTER TABLE worker_startup_context ADD COLUMN selection_suspended INTEGER NOT NULL DEFAULT 0 CHECK(selection_suspended IN (0,1));
            UPDATE worker_startup_context SET selection_suspended = 1;")?;
    }
    tx.pragma_update(
        None,
        "user_version",
        crate::CONVERSATION_SELECTION_SCHEMA_VERSION,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_domain::ProviderKind;

    fn fresh_after(previous: ConversationRecoveryAttempt) -> ConversationRecoveryAttempt {
        let mut recovery = ConversationRecovery::from_attempt(previous).unwrap();
        recovery.observe(
            previous,
            swarm_domain::ConversationRecoveryEvidence::ContextUnavailable,
        );
        let ConversationRecoveryState::Attempt { attempt } = recovery.state() else {
            panic!("expected final fresh attempt");
        };
        attempt
    }

    #[test]
    fn continuation_handoff_survives_reopen_and_records_fresh_context_once() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("successor.sqlite");
        let store = TaskStore::open(&path).unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let previous = WorkerSessionId::new();
        let successor = WorkerSessionId::new();
        let previous_attempt = attempt();
        let fresh = fresh_after(previous_attempt);
        store.bind_worker_session(worker.id, previous).unwrap();
        let pin = store
            .get_worker_profile(worker.id)
            .unwrap()
            .provider_conversation_id;
        assert!(
            store
                .reconcile_continuation_successor(previous, previous_attempt, successor, fresh)
                .unwrap()
        );
        drop(store);
        let store = TaskStore::open(&path).unwrap();
        let profile = store.get_worker_profile(worker.id).unwrap();
        assert_eq!(profile.active_session_id, Some(successor));
        assert_eq!(profile.provider_conversation_id, pin);
        assert!(
            store
                .continuation_successor_bound(previous, successor)
                .unwrap()
        );
        assert!(
            !store
                .reconcile_continuation_successor(previous, previous_attempt, successor, fresh)
                .unwrap()
        );
        let conversation = ProviderConversationId::new();
        assert!(matches!(
            store
                .reconcile_provider_start(
                    successor,
                    fresh,
                    ProviderSessionStartKind::New,
                    conversation
                )
                .unwrap(),
            Some(ConversationRecoveryState::Fresh { .. })
        ));
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            Some(conversation)
        );
        store.release_worker_session(successor).unwrap();
        assert!(
            !store
                .continuation_successor_bound(previous, successor)
                .unwrap()
        );
    }

    /// The successor relaunches from its parent's settings file, so it is
    /// behind on a setting that changed after the parent started, however
    /// recently the successor itself began (ADR 0132).
    #[test]
    fn a_continuation_successor_keeps_its_parents_launch_record() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let previous = WorkerSessionId::new();
        let successor = WorkerSessionId::new();
        let previous_attempt = attempt();
        store.bind_worker_session(worker.id, previous).unwrap();
        store
            .record_worker_launch_choices(
                worker.id,
                previous,
                &crate::LaunchChoices {
                    remote_control: Some(false),
                    queen_releases: Some(false),
                    task_reads: Some(false),
                    system_access: Some(swarm_domain::SystemAccess::None),
                    swarm_skills_off: Some(String::new()),
                    other_mcp: None,
                },
                1,
            )
            .unwrap();
        // Changed at time 0, before either session by the clock: only the
        // record carried across can say the successor is still without it.
        store.set_queen_releases(true, 0).unwrap();
        assert!(
            store
                .reconcile_continuation_successor(
                    previous,
                    previous_attempt,
                    successor,
                    fresh_after(previous_attempt)
                )
                .unwrap()
        );
        let behind = store
            .workers_behind_settings(&crate::SkillsOffNow::default())
            .unwrap();
        assert_eq!(behind.len(), 1);
        assert_eq!(
            behind[0].settings,
            vec![swarm_domain::RestartBoundSetting::QueenReleases]
        );
    }

    #[test]
    fn continuation_handoff_refuses_unrelated_attempt_and_manual_choice() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let previous = WorkerSessionId::new();
        let successor = WorkerSessionId::new();
        let previous_attempt = attempt();
        let fresh = fresh_after(previous_attempt);
        store.bind_worker_session(worker.id, previous).unwrap();
        assert!(
            !store
                .reconcile_continuation_successor(
                    previous,
                    previous_attempt,
                    successor,
                    fresh_after(attempt())
                )
                .unwrap()
        );
        assert!(
            !store
                .reconcile_continuation_successor(previous, previous_attempt, previous, fresh)
                .unwrap()
        );
        let manual = ProviderConversationId::new();
        store
            .repoint_provider_conversation(worker.id, &manual)
            .unwrap();
        assert!(
            !store
                .reconcile_continuation_successor(previous, previous_attempt, successor, fresh)
                .unwrap()
        );
        let profile = store.get_worker_profile(worker.id).unwrap();
        assert_eq!(profile.active_session_id, Some(previous));
        assert_eq!(profile.provider_conversation_id, Some(manual));
    }

    #[test]
    fn continuation_handoff_event_failure_rolls_back_and_can_retry() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let previous = WorkerSessionId::new();
        let successor = WorkerSessionId::new();
        let previous_attempt = attempt();
        let fresh = fresh_after(previous_attempt);
        store.bind_worker_session(worker.id, previous).unwrap();
        store.connection().unwrap().execute_batch("CREATE TRIGGER reject_successor_event BEFORE INSERT ON control_room_events BEGIN SELECT RAISE(ABORT, 'test'); END;").unwrap();
        assert!(
            store
                .reconcile_continuation_successor(previous, previous_attempt, successor, fresh)
                .is_err()
        );
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .active_session_id,
            Some(previous)
        );
        assert!(
            !store
                .continuation_successor_bound(previous, successor)
                .unwrap()
        );
        store
            .connection()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_successor_event;")
            .unwrap();
        assert!(
            store
                .reconcile_continuation_successor(previous, previous_attempt, successor, fresh)
                .unwrap()
        );
    }

    #[test]
    fn selection_projection_requires_committed_exact_evidence_and_rejects_fences() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let selected = swarm_domain::ProviderConversationSelection {
            revision: 2,
            conversation: ProviderConversationId::new(),
        };
        let candidates = [(session, selected)];
        assert!(
            store
                .confirmed_provider_selections(&candidates)
                .unwrap()
                .is_empty()
        );
        store
            .reconcile_provider_selection(session, selected)
            .unwrap();
        assert_eq!(
            store
                .confirmed_provider_selections(&candidates)
                .unwrap()
                .get(&session),
            Some(&selected)
        );
        let wrong = [(
            session,
            swarm_domain::ProviderConversationSelection {
                conversation: ProviderConversationId::new(),
                ..selected
            },
        )];
        assert!(
            store
                .confirmed_provider_selections(&wrong)
                .unwrap()
                .is_empty()
        );
        store
            .repoint_provider_conversation_fenced(
                worker.id,
                &selected.conversation,
                Some((session, 3)),
            )
            .unwrap();
        assert!(
            store
                .confirmed_provider_selections(&candidates)
                .unwrap()
                .is_empty()
        );
        let later = [(
            session,
            swarm_domain::ProviderConversationSelection {
                revision: 4,
                ..selected
            },
        )];
        store
            .reconcile_provider_selection(session, later[0].1)
            .unwrap();
        assert_eq!(
            store.confirmed_provider_selections(&later).unwrap().len(),
            1
        );
        store
            .repoint_provider_conversation(worker.id, &selected.conversation)
            .unwrap();
        assert!(
            store
                .confirmed_provider_selections(&later)
                .unwrap()
                .is_empty()
        );
        store.release_worker_session(session).unwrap();
        assert!(
            store
                .confirmed_provider_selections(&later)
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .confirmed_provider_selections(&vec![(session, selected); 257])
                .is_err()
        );
    }

    #[test]
    fn fence_readiness_requires_a_current_receipt_not_just_a_live_binding() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        assert!(
            !store
                .provider_selection_fence_ready(worker.id, session)
                .unwrap()
        );
        store.bind_worker_session(worker.id, session).unwrap();
        assert!(
            store
                .provider_selection_fence_ready(worker.id, session)
                .unwrap()
        );
        assert!(
            !store
                .provider_selection_fence_ready(worker.id, WorkerSessionId::new())
                .unwrap()
        );
        store
            .connection()
            .unwrap()
            .execute(
                "DELETE FROM worker_startup_context WHERE worker_id = ?1",
                [worker.id.to_string()],
            )
            .unwrap();
        assert!(
            !store
                .provider_selection_fence_ready(worker.id, session)
                .unwrap()
        );
        let manual = ProviderConversationId::new();
        store
            .repoint_provider_conversation(worker.id, &manual)
            .unwrap();
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            Some(manual)
        );
        store.release_worker_session(session).unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        assert!(
            store
                .provider_selection_fence_ready(worker.id, session)
                .unwrap()
        );
        store.release_worker_session(session).unwrap();
        assert!(
            !store
                .provider_selection_fence_ready(worker.id, session)
                .unwrap()
        );
    }

    #[test]
    fn selection_revisions_preserve_manual_fences_and_resume_following_after_them() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let selected = |revision| swarm_domain::ProviderConversationSelection {
            revision,
            conversation: ProviderConversationId::new(),
        };
        assert!(
            !store
                .reconcile_provider_selection(session, selected(1))
                .unwrap()
        );
        let first = selected(2);
        assert!(store.reconcile_provider_selection(session, first).unwrap());
        assert!(
            !store
                .reconcile_provider_selection(session, selected(2))
                .unwrap()
        );
        let manual = ProviderConversationId::new();
        store
            .repoint_provider_conversation_fenced(worker.id, &manual, Some((session, 4)))
            .unwrap();
        assert!(
            !store
                .reconcile_provider_selection(session, selected(3))
                .unwrap()
        );
        assert!(
            !store
                .reconcile_provider_selection(session, selected(4))
                .unwrap()
        );
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            Some(manual)
        );
        let later = selected(5);
        assert!(store.reconcile_provider_selection(session, later).unwrap());
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            Some(later.conversation)
        );
        store
            .repoint_provider_conversation(worker.id, &manual)
            .unwrap();
        assert!(
            !store
                .reconcile_provider_selection(session, selected(6))
                .unwrap()
        );
        store.release_worker_session(session).unwrap();
        let next = WorkerSessionId::new();
        store.bind_worker_session(worker.id, next).unwrap();
        assert!(
            !store
                .reconcile_provider_selection(session, selected(7))
                .unwrap()
        );
        assert!(
            store
                .reconcile_provider_selection(next, selected(2))
                .unwrap()
        );
    }

    #[test]
    fn failed_selection_event_and_wrong_session_fence_do_not_change_the_default() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let initial = store
            .get_worker_profile(worker.id)
            .unwrap()
            .provider_conversation_id;
        let selection = swarm_domain::ProviderConversationSelection {
            revision: 2,
            conversation: ProviderConversationId::new(),
        };
        assert!(
            store
                .repoint_provider_conversation_fenced(
                    worker.id,
                    &selection.conversation,
                    Some((WorkerSessionId::new(), 3))
                )
                .is_err()
        );
        store.connection().unwrap().execute_batch("CREATE TRIGGER reject_selection_event BEFORE INSERT ON control_room_events BEGIN SELECT RAISE(ABORT, 'test'); END;").unwrap();
        assert!(
            store
                .reconcile_provider_selection(session, selection)
                .is_err()
        );
        assert_eq!(
            store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM worker_explicit_conversation_choices",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            initial
        );
        store
            .connection()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_selection_event;")
            .unwrap();
        assert!(
            store
                .reconcile_provider_selection(session, selection)
                .unwrap()
        );
    }

    /// ADR 0148: a successor does not inherit a grant (ADR 0129), so the
    /// handover takes down the command cards the previous session left waiting.
    #[test]
    fn a_continuation_handover_takes_the_previous_sessions_command_cards_down() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let previous = WorkerSessionId::new();
        store.bind_worker_session(worker.id, previous).unwrap();
        let task = store.create_task("Still open", "/workspace").unwrap();
        let card = store
            .create_decision_request(&crate::NewDecisionRequest {
                requesting_worker_id: worker.id,
                task_id: Some(task.id),
                kind: swarm_domain::DecisionRequestKind::Approval,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Run one command?",
                summary: "One read of a count.",
                reason: "The permission check denied it.",
                risk: "",
                evidence: "",
                suggested_action: "",
                allowed_actions: &[],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: Some("curl -sS https://example.test/count"),
                requested_script: None,
            })
            .unwrap()
            .id;
        let previous_attempt = attempt();
        assert!(
            store
                .reconcile_continuation_successor(
                    previous,
                    previous_attempt,
                    WorkerSessionId::new(),
                    fresh_after(previous_attempt),
                )
                .unwrap()
        );
        let card = store.get_decision_request(card).unwrap();
        assert_eq!(card.state, swarm_domain::DecisionRequestState::Withdrawn);
        assert!(
            card.withdrawal_reason
                .is_some_and(|why| why.contains("session"))
        );
    }

    fn attempt() -> ConversationRecoveryAttempt {
        let ConversationRecoveryState::Attempt { attempt } =
            ConversationRecovery::new(None, true).state()
        else {
            panic!("attempt");
        };
        attempt
    }

    fn exact_attempt(conversation: ProviderConversationId) -> ConversationRecoveryAttempt {
        let ConversationRecoveryState::Attempt { attempt } =
            ConversationRecovery::new(Some(conversation), true).state()
        else {
            panic!("expected exact attempt");
        };
        attempt
    }

    #[test]
    fn explicit_choice_migration_does_not_backfill_existing_defaults() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("migration.sqlite");
        let store = TaskStore::open(&path).unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let conversation = worker.provider_conversation_id.unwrap();
        store
            .connection()
            .unwrap()
            .execute_batch(
                "DROP TABLE worker_explicit_conversation_choices; PRAGMA user_version = 139;",
            )
            .unwrap();
        drop(store);
        let store = TaskStore::open(&path).unwrap();
        assert_eq!(
            store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM worker_explicit_conversation_choices",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            Some(conversation)
        );
    }

    #[test]
    fn explicit_choice_survives_reopen_but_requires_exact_startup_confirmation() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("choice.sqlite");
        let store = TaskStore::open(&path).unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let first = WorkerSessionId::new();
        store.bind_worker_session(worker.id, first).unwrap();
        let conversation = ProviderConversationId::new();
        store
            .reconcile_provider_selection(
                first,
                swarm_domain::ProviderConversationSelection {
                    revision: 2,
                    conversation,
                },
            )
            .unwrap();
        store.release_worker_session(first).unwrap();
        drop(store);
        let store = TaskStore::open(&path).unwrap();
        let next = WorkerSessionId::new();
        store.bind_worker_session(worker.id, next).unwrap();
        let selection = swarm_domain::ProviderConversationSelection {
            revision: 1,
            conversation,
        };
        let candidates = [(next, selection)];
        assert!(
            store
                .confirmed_provider_selections(&candidates)
                .unwrap()
                .is_empty()
        );
        store
            .reconcile_provider_start(
                next,
                exact_attempt(conversation),
                ProviderSessionStartKind::Resumed,
                conversation,
            )
            .unwrap();
        assert_eq!(
            store
                .confirmed_provider_selections(&candidates)
                .unwrap()
                .get(&next),
            Some(&selection)
        );
        assert!(
            store
                .confirmed_provider_selections(&[(first, selection)])
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .confirmed_provider_selections(&[(
                    next,
                    swarm_domain::ProviderConversationSelection {
                        conversation: ProviderConversationId::new(),
                        ..selection
                    }
                )])
                .unwrap()
                .is_empty()
        );
        store
            .repoint_provider_conversation_fenced(worker.id, &conversation, Some((next, 3)))
            .unwrap();
        assert!(
            store
                .confirmed_provider_selections(&candidates)
                .unwrap()
                .is_empty()
        );
        store.release_worker_session(next).unwrap();
        let last = WorkerSessionId::new();
        store.bind_worker_session(worker.id, last).unwrap();
        // Native continuation is not exact restoration of the explicit choice.
        store
            .reconcile_provider_start(
                last,
                attempt(),
                ProviderSessionStartKind::Resumed,
                conversation,
            )
            .unwrap();
        assert!(
            store
                .confirmed_provider_selections(&[(last, selection)])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn startup_match_without_explicit_choice_does_not_acquire_intent() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let conversation = worker.provider_conversation_id.unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        store
            .reconcile_provider_start(
                session,
                exact_attempt(conversation),
                ProviderSessionStartKind::Resumed,
                conversation,
            )
            .unwrap();
        let candidates = [(
            session,
            swarm_domain::ProviderConversationSelection {
                revision: 1,
                conversation,
            },
        )];
        assert!(
            store
                .confirmed_provider_selections(&candidates)
                .unwrap()
                .is_empty()
        );
        // Selecting even the existing default records intent, but does not claim
        // that the current terminal moved or bypass its suspended binding.
        store
            .repoint_provider_conversation(worker.id, &conversation)
            .unwrap();
        assert!(
            store
                .confirmed_provider_selections(&candidates)
                .unwrap()
                .is_empty()
        );
        store.release_worker_session(session).unwrap();
        let next = WorkerSessionId::new();
        store.bind_worker_session(worker.id, next).unwrap();
        store
            .reconcile_provider_start(
                next,
                exact_attempt(conversation),
                ProviderSessionStartKind::Resumed,
                conversation,
            )
            .unwrap();
        assert_eq!(
            store
                .confirmed_provider_selections(&[(next, candidates[0].1)])
                .unwrap()
                .len(),
            1
        );
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_profiles SET workspace = '/different' WHERE id = ?1",
                [worker.id.to_string()],
            )
            .unwrap();
        assert!(
            store
                .confirmed_provider_selections(&[(next, candidates[0].1)])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn selection_migration_preserves_prior_manual_override() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("selection.sqlite");
        let store = TaskStore::open(&path).unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        store
            .reconcile_provider_start(
                session,
                attempt(),
                ProviderSessionStartKind::Resumed,
                ProviderConversationId::new(),
            )
            .unwrap();
        let manual = ProviderConversationId::new();
        store
            .repoint_provider_conversation(worker.id, &manual)
            .unwrap();
        crate::review_answers::remove_schema_for_test(&store.connection().unwrap()).unwrap();
        store.connection().unwrap().execute_batch("DROP TRIGGER task_dispatch_queue_entered; DROP TRIGGER task_dispatch_queue_rearmed; ALTER TABLE task_dispatches DROP COLUMN queue_entered_at; ALTER TABLE task_dispatches DROP COLUMN queue_age_lower_bound; DROP TABLE operator_submissions; DROP TABLE operator_statement_resolutions; DROP TABLE operator_statements; ALTER TABLE task_dispatches DROP COLUMN generation; ALTER TABLE worker_startup_context DROP COLUMN selection_revision; ALTER TABLE worker_startup_context DROP COLUMN selection_suspended; PRAGMA user_version = 127;").unwrap();
        drop(store);
        let store = TaskStore::open(&path).unwrap();
        assert!(
            !store
                .reconcile_provider_selection(
                    session,
                    swarm_domain::ProviderConversationSelection {
                        revision: 2,
                        conversation: ProviderConversationId::new()
                    }
                )
                .unwrap()
        );
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            Some(manual)
        );
    }

    #[test]
    fn outcome_projection_is_bounded_and_rejects_corruption_or_ended_binding() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        assert!(
            store
                .provider_recovery_outcomes(&[session])
                .unwrap()
                .is_empty()
        );
        store
            .reconcile_provider_start(
                session,
                attempt(),
                ProviderSessionStartKind::Resumed,
                ProviderConversationId::new(),
            )
            .unwrap();
        assert!(
            store
                .provider_recovery_outcomes(&[WorkerSessionId::new()])
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .provider_recovery_outcomes(&vec![session; 257])
                .is_err()
        );
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_startup_context SET outcome = 'invalid' WHERE session_id = ?1",
                [session.to_string()],
            )
            .unwrap();
        assert!(store.provider_recovery_outcomes(&[session]).is_err());
        store.release_worker_session(session).unwrap();
        assert!(
            store
                .provider_recovery_outcomes(&[session])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn migration_does_not_guess_context_for_existing_sessions() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("old.sqlite");
        let store = TaskStore::open(&path).unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let original = store
            .get_worker_profile(worker.id)
            .unwrap()
            .provider_conversation_id;
        crate::review_answers::remove_schema_for_test(&store.connection().unwrap()).unwrap();
        store
            .connection()
            .unwrap()
            .execute_batch("DROP TRIGGER task_dispatch_queue_entered; DROP TRIGGER task_dispatch_queue_rearmed; ALTER TABLE task_dispatches DROP COLUMN queue_entered_at; ALTER TABLE task_dispatches DROP COLUMN queue_age_lower_bound; DROP TABLE operator_submissions; DROP TABLE operator_statement_resolutions; DROP TABLE operator_statements; ALTER TABLE task_dispatches DROP COLUMN generation; DROP TABLE worker_startup_context; PRAGMA user_version = 126;")
            .unwrap();
        drop(store);
        let store = TaskStore::open(&path).unwrap();
        assert_eq!(
            store
                .reconcile_provider_start(
                    session,
                    attempt(),
                    ProviderSessionStartKind::Resumed,
                    ProviderConversationId::new()
                )
                .unwrap(),
            None
        );
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            original
        );
    }

    #[test]
    fn startup_reconciliation_persists_once_and_preserves_binding() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("recovery.sqlite");
        let store = TaskStore::open(&path).unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let chosen = ProviderConversationId::new();
        let attempt = attempt();
        assert!(matches!(
            store
                .reconcile_provider_start(
                    session,
                    attempt,
                    ProviderSessionStartKind::Resumed,
                    chosen
                )
                .unwrap(),
            Some(ConversationRecoveryState::Restored {
                via_continue: true,
                ..
            })
        ));
        drop(store);
        let store = TaskStore::open(&path).unwrap();
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            Some(chosen)
        );
        assert!(matches!(
            store
                .provider_recovery_outcomes(&[session])
                .unwrap()
                .get(&session),
            Some(ConversationRecoveryState::Restored { .. })
        ));
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .active_session_id,
            Some(session)
        );
        assert_eq!(
            store
                .reconcile_provider_start(
                    session,
                    attempt,
                    ProviderSessionStartKind::Resumed,
                    ProviderConversationId::new()
                )
                .unwrap(),
            None
        );
    }

    #[test]
    fn startup_reconciliation_cannot_undo_operator_choice_or_replace_session() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let original = ProviderConversationId::new();
        store
            .repoint_provider_conversation(worker.id, &original)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        store
            .repoint_provider_conversation(worker.id, &ProviderConversationId::new())
            .unwrap();
        store
            .repoint_provider_conversation(worker.id, &original)
            .unwrap();
        assert_eq!(
            store
                .reconcile_provider_start(
                    session,
                    attempt(),
                    ProviderSessionStartKind::Resumed,
                    ProviderConversationId::new()
                )
                .unwrap(),
            None
        );
        store.release_worker_session(session).unwrap();
        let next = WorkerSessionId::new();
        store.bind_worker_session(worker.id, next).unwrap();
        assert_eq!(
            store
                .reconcile_provider_start(
                    session,
                    attempt(),
                    ProviderSessionStartKind::Resumed,
                    ProviderConversationId::new()
                )
                .unwrap(),
            None
        );
        // New context cannot masquerade as a successful continuation.
        assert!(matches!(
            store
                .reconcile_provider_start(
                    next,
                    attempt(),
                    ProviderSessionStartKind::New,
                    ProviderConversationId::new()
                )
                .unwrap(),
            Some(ConversationRecoveryState::Manual { .. })
        ));
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            Some(original)
        );
    }

    #[test]
    fn startup_reconciliation_event_failure_rolls_back_pin_and_receipt() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Poppy", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let chosen = ProviderConversationId::new();
        let previous = store
            .get_worker_profile(worker.id)
            .unwrap()
            .provider_conversation_id;
        store.connection().unwrap().execute_batch("CREATE TRIGGER reject_recovery_event BEFORE INSERT ON control_room_events BEGIN SELECT RAISE(ABORT, 'test'); END;").unwrap();
        assert!(
            store
                .reconcile_provider_start(
                    session,
                    attempt(),
                    ProviderSessionStartKind::Resumed,
                    chosen
                )
                .is_err()
        );
        assert_eq!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .provider_conversation_id,
            previous
        );
        store
            .connection()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_recovery_event;")
            .unwrap();
        assert!(
            store
                .reconcile_provider_start(
                    session,
                    attempt(),
                    ProviderSessionStartKind::Resumed,
                    chosen
                )
                .unwrap()
                .is_some()
        );
    }
}
