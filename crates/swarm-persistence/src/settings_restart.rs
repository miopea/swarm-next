//! Which running workers still carry an older value of a setting they read
//! only when they start (ADR 0132), and the record of what each launch carried
//! that the answer is judged by. The rule is `swarm_domain::settings_restart`.

use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, params};
use swarm_domain::{
    LaunchedValue, RestartBoundSetting, SystemAccess, WorkerId, WorkerSessionId,
    session_behind_setting,
};

use crate::{TaskStore, TaskStoreError, worker_model, worker_skills};

pub(crate) fn migrate_worker_launch_choices(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS worker_launch_choices (
             worker_id TEXT PRIMARY KEY REFERENCES worker_profiles(id) ON DELETE CASCADE,
             session_id TEXT NOT NULL,
             remote_control INTEGER CHECK (remote_control IN (0, 1)),
             queen_releases INTEGER CHECK (queen_releases IN (0, 1)),
             system_access TEXT,
             launched_at INTEGER NOT NULL
         );",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Whether one worker loads MCP servers besides Swarm's, when that last changed,
/// and what its latest launch carried of it (ADR 0355).
pub(crate) fn migrate_other_mcp(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    for (table, column, kind) in [
        (
            "worker_profiles",
            "other_mcp",
            "INTEGER NOT NULL DEFAULT 0 CHECK (other_mcp IN (0, 1))",
        ),
        ("worker_profiles", "other_mcp_changed_at", "INTEGER"),
        (
            "worker_launch_choices",
            "other_mcp",
            "INTEGER CHECK (other_mcp IN (0, 1))",
        ),
    ] {
        crate::add_column_once(transaction, table, column, kind, version)?;
    }
    Ok(())
}

/// The choices Swarm wrote beside a Claude worker's config before it started.
/// `None` is a choice it could not write.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LaunchChoices {
    pub remote_control: Option<bool>,
    pub queen_releases: Option<bool>,
    pub task_reads: Option<bool>,
    pub system_access: Option<SystemAccess>,
    /// The skills this worker's role is offered that the operator had turned
    /// off when Swarm wrote its skills folder (ADR 0191), as
    /// [`SkillsOffNow`] spells them.
    pub swarm_skills_off: Option<String>,
    /// Whether its launch loaded the operator's other MCP servers (ADR 0355).
    pub other_mcp: Option<bool>,
}

/// For each role, the skills it is offered that the operator has turned off
/// now, sorted and joined by commas (ADR 0191).
///
/// The API knows which skill serves which role; this store only compares what
/// a launch carried with this. Spelled per role, so turning off a skill Queen
/// is never offered asks nothing of her.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SkillsOffNow {
    pub queen: String,
    pub worker: String,
}

/// A running worker that started on an older value of at least one setting it
/// reads only when it starts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkerBehindSettings {
    pub worker_id: WorkerId,
    pub name: String,
    /// In the order `RestartBoundSetting` declares them, never empty.
    pub settings: Vec<RestartBoundSetting>,
}

/// A Hive-wide on/off choice and when the operator last changed it.
fn hive_choice(
    connection: &Connection,
    table: &str,
) -> Result<(bool, Option<i64>), TaskStoreError> {
    Ok(connection
        .query_row(
            &format!("SELECT enabled, updated_at FROM {table} WHERE singleton = 1"),
            [],
            |row| Ok((row.get::<_, bool>(0)?, Some(row.get::<_, i64>(1)?))),
        )
        .optional()?
        .unwrap_or((false, None)))
}

fn launched<T>(recorded: bool, value: Option<T>) -> LaunchedValue<T> {
    match (recorded, value) {
        (false, _) => LaunchedValue::Unrecorded,
        (true, Some(value)) => LaunchedValue::Wrote(value),
        (true, None) => LaunchedValue::NotWritten,
    }
}

struct RunningClaudeWorker {
    worker_id: String,
    name: String,
    is_queen: bool,
    started_at: i64,
    system_access: SystemAccess,
    system_access_changed_at: Option<i64>,
    /// Whether the launch record belongs to this session, not an earlier one.
    recorded: bool,
    remote_control: Option<bool>,
    queen_releases: Option<bool>,
    task_reads: Option<bool>,
    launched_system_access: Option<SystemAccess>,
    swarm_skills_off: Option<String>,
    other_mcp: bool,
    other_mcp_changed_at: Option<i64>,
    launched_other_mcp: Option<bool>,
}

fn running_claude_workers(
    connection: &Connection,
) -> Result<Vec<RunningClaudeWorker>, TaskStoreError> {
    // Bounded by the live sessions, one per worker, that the terminal host
    // holds.
    let mut statement = connection.prepare(
        "SELECT worker.id, worker.name, worker.role, session.started_at,
                worker.system_access,
                (SELECT MAX(change.changed_at) FROM worker_system_access_changes AS change
                 WHERE change.worker_id = worker.id),
                launch.session_id = session.session_id,
                launch.remote_control, launch.queen_releases, launch.system_access,
                launch.task_reads, launch.swarm_skills_off,
                worker.other_mcp, worker.other_mcp_changed_at, launch.other_mcp
         FROM worker_sessions AS session
         JOIN worker_profiles AS worker ON worker.id = session.worker_id
         LEFT JOIN worker_launch_choices AS launch ON launch.worker_id = session.worker_id
         WHERE session.ended_at IS NULL
           AND worker.provider = 'claude_code'
           AND worker.archived_at IS NULL
         ORDER BY worker.name",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(RunningClaudeWorker {
            worker_id: row.get(0)?,
            name: row.get(1)?,
            is_queen: row.get::<_, String>(2)? == "queen",
            started_at: row.get(3)?,
            system_access: SystemAccess::from_stored(&row.get::<_, String>(4)?),
            system_access_changed_at: row.get(5)?,
            recorded: row.get::<_, Option<bool>>(6)?.unwrap_or(false),
            remote_control: row.get(7)?,
            queen_releases: row.get(8)?,
            launched_system_access: row
                .get::<_, Option<String>>(9)?
                .map(|stored| SystemAccess::from_stored(&stored)),
            task_reads: row.get(10)?,
            swarm_skills_off: row.get(11)?,
            other_mcp: row.get(12)?,
            other_mcp_changed_at: row.get(13)?,
            launched_other_mcp: row.get(14)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// What a session's launch carried of the skills that were off.
///
/// ⚠️ A MISSING VALUE IS JUDGED BY TIME, NOT AS ONE SWARM COULD NOT WRITE. A
/// launch recorded by a release from before this one has no value here, and
/// reading that as "not written" would ask the operator to restart every
/// running worker the moment the release lands, for a choice nobody made. A
/// folder the API could not write records no value either, and is judged the
/// same way: behind only once a skill has changed since it started.
fn launched_skills_off(worker: &RunningClaudeWorker) -> LaunchedValue<String> {
    match (worker.recorded, &worker.swarm_skills_off) {
        (true, Some(off)) => LaunchedValue::Wrote(off.clone()),
        _ => LaunchedValue::Unrecorded,
    }
}

fn behind_from(
    connection: &Connection,
    skills_off_now: &SkillsOffNow,
) -> Result<Vec<WorkerBehindSettings>, TaskStoreError> {
    let (remote_control, remote_control_changed) =
        hive_choice(connection, "worker_remote_control_settings")?;
    let (queen_releases, queen_releases_changed) =
        hive_choice(connection, "queen_release_settings")?;
    let (task_reads, task_reads_changed) = hive_choice(connection, "task_read_settings")?;
    let skills_changed = worker_skills::last_changed(connection)?;
    let short_of_model =
        worker_model::workers_short_of(connection, worker_model::effective_model(connection)?)?;
    let mut behind = Vec::new();
    for worker in running_claude_workers(connection)? {
        let worker_id = WorkerId::from_str(&worker.worker_id)
            .map_err(|_| TaskStoreError::IntegrityFailure("invalid worker identity".into()))?;
        let mut settings = Vec::new();
        if short_of_model.contains(&worker_id) {
            settings.push(RestartBoundSetting::WorkerModel);
        }
        if session_behind_setting(
            launched(worker.recorded, worker.remote_control),
            &remote_control,
            remote_control_changed,
            worker.started_at,
        ) {
            settings.push(RestartBoundSetting::RemoteControl);
        }
        // Queen takes it in her review prompt at her next review; she never
        // runs the release commands the auto-mode rule allows.
        if !worker.is_queen
            && session_behind_setting(
                launched(worker.recorded, worker.queen_releases),
                &queen_releases,
                queen_releases_changed,
                worker.started_at,
            )
        {
            settings.push(RestartBoundSetting::QueenReleases);
        }
        // Queen holds no task to read for, so the read rule does nothing for
        // her and she is never asked to restart for it.
        if !worker.is_queen
            && session_behind_setting(
                launched(worker.recorded, worker.task_reads),
                &task_reads,
                task_reads_changed,
                worker.started_at,
            )
        {
            settings.push(RestartBoundSetting::TaskReads);
        }
        if session_behind_setting(
            launched(worker.recorded, worker.launched_system_access),
            &worker.system_access,
            worker.system_access_changed_at,
            worker.started_at,
        ) {
            settings.push(RestartBoundSetting::SystemAccess);
        }
        let skills_off = if worker.is_queen {
            &skills_off_now.queen
        } else {
            &skills_off_now.worker
        };
        if session_behind_setting(
            launched_skills_off(&worker),
            skills_off,
            skills_changed,
            worker.started_at,
        ) {
            settings.push(RestartBoundSetting::SwarmSkills);
        }
        // A missing value is judged by time, as the skills above are.
        if session_behind_setting(
            launched(
                worker.recorded && worker.launched_other_mcp.is_some(),
                worker.launched_other_mcp,
            ),
            &worker.other_mcp,
            worker.other_mcp_changed_at,
            worker.started_at,
        ) {
            settings.push(RestartBoundSetting::OtherMcp);
        }
        if !settings.is_empty() {
            behind.push(WorkerBehindSettings {
                worker_id,
                name: worker.name,
                settings,
            });
        }
    }
    Ok(behind)
}

impl TaskStore {
    /// Records what Swarm wrote beside a Claude worker's config for the
    /// session that just started from it.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn record_worker_launch_choices(
        &self,
        worker_id: WorkerId,
        session_id: WorkerSessionId,
        choices: &LaunchChoices,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        self.connection()?.execute(
            "INSERT INTO worker_launch_choices
                 (worker_id, session_id, remote_control, queen_releases, system_access, launched_at,
                  task_reads, swarm_skills_off, other_mcp)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(worker_id) DO UPDATE SET
                 session_id = excluded.session_id,
                 remote_control = excluded.remote_control,
                 queen_releases = excluded.queen_releases,
                 system_access = excluded.system_access,
                 launched_at = excluded.launched_at,
                 task_reads = excluded.task_reads,
                 swarm_skills_off = excluded.swarm_skills_off,
                 other_mcp = excluded.other_mcp",
            params![
                worker_id.to_string(),
                session_id.to_string(),
                choices.remote_control,
                choices.queen_releases,
                choices.system_access.map(SystemAccess::as_str),
                now,
                choices.task_reads,
                choices.swarm_skills_off.as_deref(),
                choices.other_mcp
            ],
        )?;
        Ok(())
    }

    /// The running Claude workers still carrying an older value of a setting
    /// they read only when they start, by name.
    ///
    /// # Errors
    /// Returns persistence failures and stored identities that do not parse.
    pub fn workers_behind_settings(
        &self,
        skills_off_now: &SkillsOffNow,
    ) -> Result<Vec<WorkerBehindSettings>, TaskStoreError> {
        let connection = self.connection()?;
        behind_from(&connection, skills_off_now)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{ProviderKind, WorkerModel};

    use super::*;

    fn running(store: &TaskStore, name: &str) -> (WorkerId, WorkerSessionId) {
        let worker = store
            .create_worker(
                name,
                ProviderKind::ClaudeCode,
                &format!("/workspace/{name}"),
                false,
                0,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        (worker.id, session)
    }

    fn launch(store: &TaskStore, (worker, session): (WorkerId, WorkerSessionId)) {
        store
            .record_worker_launch_choices(
                worker,
                session,
                &LaunchChoices {
                    remote_control: Some(store.worker_remote_control().unwrap()),
                    queen_releases: Some(store.queen_releases().unwrap()),
                    task_reads: Some(store.task_reads().unwrap()),
                    system_access: Some(store.get_worker_profile(worker).unwrap().system_access),
                    swarm_skills_off: Some(String::new()),
                    other_mcp: None,
                },
                0,
            )
            .unwrap();
    }

    fn behind(store: &TaskStore) -> Vec<(String, Vec<RestartBoundSetting>)> {
        behind_with(store, &SkillsOffNow::default())
    }

    fn behind_with(
        store: &TaskStore,
        skills_off_now: &SkillsOffNow,
    ) -> Vec<(String, Vec<RestartBoundSetting>)> {
        store
            .workers_behind_settings(skills_off_now)
            .unwrap()
            .into_iter()
            .map(|worker| (worker.name, worker.settings))
            .collect()
    }

    #[test]
    fn a_worker_is_behind_only_until_it_starts_on_the_current_settings() {
        let store = TaskStore::in_memory().unwrap();
        let petal = running(&store, "petal");
        launch(&store, petal);
        assert_eq!(behind(&store), vec![]);

        store.set_queen_releases(true, 10).unwrap();
        store.set_worker_remote_control(true, 10).unwrap();
        assert_eq!(
            behind(&store),
            vec![(
                "petal".to_owned(),
                vec![
                    RestartBoundSetting::RemoteControl,
                    RestartBoundSetting::QueenReleases
                ]
            )]
        );

        // Turned back off before anyone restarted: what petal started with is
        // current again, and nothing is asked of it.
        store.set_worker_remote_control(false, 11).unwrap();
        assert_eq!(
            behind(&store),
            vec![("petal".to_owned(), vec![RestartBoundSetting::QueenReleases])]
        );

        // A restart is a new session, launched on what is current now.
        store.release_worker_session(petal.1).unwrap();
        let restarted = WorkerSessionId::new();
        store.bind_worker_session(petal.0, restarted).unwrap();
        assert_eq!(
            behind(&store),
            vec![],
            "the earlier session's record says Queen releases was off, and says \
             nothing about this one, which started after the change"
        );
        launch(&store, (petal.0, restarted));
        assert_eq!(behind(&store), vec![]);
    }

    #[test]
    fn a_choice_swarm_could_not_write_is_not_assumed_to_have_arrived() {
        let store = TaskStore::in_memory().unwrap();
        let (worker, session) = running(&store, "petal");
        store
            .record_worker_launch_choices(
                worker,
                session,
                &LaunchChoices {
                    remote_control: Some(false),
                    queen_releases: None,
                    task_reads: Some(false),
                    system_access: Some(SystemAccess::None),
                    swarm_skills_off: None,
                    other_mcp: None,
                },
                0,
            )
            .unwrap();
        assert_eq!(
            behind(&store),
            vec![("petal".to_owned(), vec![RestartBoundSetting::QueenReleases])]
        );
    }

    #[test]
    fn queen_and_stopped_workers_are_not_asked_to_restart_for_releases() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let queen_session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, queen_session).unwrap();
        launch(&store, (queen.id, queen_session));
        let resting = running(&store, "resting");
        launch(&store, resting);
        store.release_worker_session(resting.1).unwrap();

        store.set_queen_releases(true, 10).unwrap();
        assert_eq!(behind(&store), vec![]);

        // Remote Control does reach Queen at her next start.
        store.set_worker_remote_control(true, 10).unwrap();
        assert_eq!(
            behind(&store),
            vec![(queen.name, vec![RestartBoundSetting::RemoteControl])]
        );
    }

    /// ADR 0146: turning task reads on asks a running worker to restart for it,
    /// never Queen or a stopped worker, and a launch that could not carry the
    /// choice is not assumed to have it.
    #[test]
    fn task_reads_reach_running_workers_and_never_queen() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let queen_session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, queen_session).unwrap();
        launch(&store, (queen.id, queen_session));
        let petal = running(&store, "petal");
        launch(&store, petal);
        let resting = running(&store, "resting");
        launch(&store, resting);
        store.release_worker_session(resting.1).unwrap();

        store.set_task_reads(true, 10).unwrap();
        assert_eq!(
            behind(&store),
            vec![("petal".to_owned(), vec![RestartBoundSetting::TaskReads])]
        );

        launch(&store, petal);
        assert_eq!(behind(&store), vec![]);

        store
            .record_worker_launch_choices(
                petal.0,
                petal.1,
                &LaunchChoices {
                    remote_control: Some(false),
                    queen_releases: Some(false),
                    task_reads: None,
                    system_access: Some(SystemAccess::None),
                    swarm_skills_off: None,
                    other_mcp: None,
                },
                0,
            )
            .unwrap();
        assert_eq!(
            behind(&store),
            vec![("petal".to_owned(), vec![RestartBoundSetting::TaskReads])]
        );
    }

    #[test]
    fn a_session_from_before_the_record_is_judged_by_when_the_setting_changed() {
        let store = TaskStore::in_memory().unwrap();
        running(&store, "petal");
        assert_eq!(
            behind(&store),
            vec![],
            "nothing has changed since it started"
        );

        // Long after the session started: started_at is now, by the clock.
        store.set_queen_releases(true, i64::MAX).unwrap();
        assert_eq!(
            behind(&store),
            vec![("petal".to_owned(), vec![RestartBoundSetting::QueenReleases])]
        );
    }

    /// ADR 0355. A launch recorded by an earlier release says nothing of it, so
    /// nobody is asked to restart until the setting changes.
    #[test]
    fn loading_other_mcp_servers_asks_for_a_restart_until_a_launch_carries_it() {
        let store = TaskStore::in_memory().unwrap();
        let (worker, session) = running(&store, "Aster");
        let launch = |other_mcp| {
            let choices = LaunchChoices {
                remote_control: Some(false),
                queen_releases: Some(false),
                task_reads: Some(false),
                system_access: Some(SystemAccess::None),
                swarm_skills_off: Some(String::new()),
                other_mcp,
            };
            store
                .record_worker_launch_choices(worker, session, &choices, 1)
                .unwrap();
        };
        let behind = || {
            store
                .workers_behind_settings(&SkillsOffNow::default())
                .unwrap()
                .into_iter()
                .flat_map(|worker| worker.settings)
                .filter(|setting| *setting == RestartBoundSetting::OtherMcp)
                .count()
        };
        let set = |on| {
            store
                .update_worker_profile(
                    worker,
                    &crate::WorkerProfileEdit {
                        other_mcp: Some(on),
                        ..crate::WorkerProfileEdit::default()
                    },
                )
                .unwrap()
        };
        launch(None);
        assert_eq!(behind(), 0);
        assert!(!set(false).other_mcp);
        assert_eq!(behind(), 0, "saving the same answer changes nothing");
        assert!(set(true).other_mcp);
        assert_eq!(behind(), 1);
        launch(Some(false));
        assert_eq!(behind(), 1);
        launch(Some(true));
        assert_eq!(behind(), 0);
        set(false);
        assert_eq!(behind(), 1);
    }

    #[test]
    fn system_access_and_the_model_are_named_for_the_worker_they_reach() {
        let store = TaskStore::in_memory().unwrap();
        let petal = running(&store, "petal");
        let thistle = running(&store, "thistle");
        launch(&store, petal);
        launch(&store, thistle);
        store
            .record_worker_launch_model(petal.0, petal.1, None, 0)
            .unwrap();
        store
            .record_worker_launch_model(thistle.0, thistle.1, Some("sonnet"), 0)
            .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_profiles SET system_access = 'inspect' WHERE id = ?1",
                [thistle.0.to_string()],
            )
            .unwrap();
        store.set_worker_model(WorkerModel::Sonnet, 10).unwrap();
        assert_eq!(
            behind(&store),
            vec![
                ("petal".to_owned(), vec![RestartBoundSetting::WorkerModel]),
                (
                    "thistle".to_owned(),
                    vec![RestartBoundSetting::SystemAccess]
                ),
            ]
        );
    }

    /// ADR 0191: turning a skill off asks only the running workers whose role
    /// is offered it, and a restart onto the new choice clears it.
    #[test]
    fn a_skill_turned_off_asks_only_the_roles_it_serves() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let queen_session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, queen_session).unwrap();
        launch(&store, (queen.id, queen_session));
        let petal = running(&store, "petal");
        launch(&store, petal);

        // The checkpoint is a worker's skill, and Queen is never offered it.
        store
            .set_worker_skill_enabled("swarm-checkpoint", false, 10)
            .unwrap();
        let now = SkillsOffNow {
            queen: String::new(),
            worker: "swarm-checkpoint".to_owned(),
        };
        assert_eq!(
            behind_with(&store, &now),
            vec![("petal".to_owned(), vec![RestartBoundSetting::SwarmSkills])]
        );

        store
            .record_worker_launch_choices(
                petal.0,
                petal.1,
                &LaunchChoices {
                    remote_control: Some(false),
                    queen_releases: Some(false),
                    task_reads: Some(false),
                    system_access: Some(SystemAccess::None),
                    swarm_skills_off: Some("swarm-checkpoint".to_owned()),
                    other_mcp: None,
                },
                0,
            )
            .unwrap();
        assert_eq!(behind_with(&store, &now), vec![]);
    }

    /// ADR 0191: a launch an earlier release recorded carries nothing of the
    /// skills, and is not read as one Swarm failed to write, which would ask
    /// for every running worker to restart the moment the release lands.
    #[test]
    fn a_launch_that_recorded_no_skills_is_judged_by_when_a_skill_changed() {
        let store = TaskStore::in_memory().unwrap();
        let (worker, session) = running(&store, "petal");
        store
            .record_worker_launch_choices(
                worker,
                session,
                &LaunchChoices {
                    remote_control: Some(false),
                    queen_releases: Some(false),
                    task_reads: Some(false),
                    system_access: Some(SystemAccess::None),
                    swarm_skills_off: None,
                    other_mcp: None,
                },
                0,
            )
            .unwrap();
        let now = SkillsOffNow {
            queen: String::new(),
            worker: "task".to_owned(),
        };
        assert_eq!(
            behind_with(&store, &now),
            vec![],
            "nothing has changed since it started"
        );

        // Long after the session started: started_at is now, by the clock.
        store
            .set_worker_skill_enabled("task", false, i64::MAX)
            .unwrap();
        assert_eq!(
            behind_with(&store, &now),
            vec![("petal".to_owned(), vec![RestartBoundSetting::SwarmSkills])]
        );
    }
}
