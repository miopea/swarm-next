//! Persisted operator schedule and IANA clock conversion. Policy stays in domain.
use chrono::{DateTime, Datelike, TimeZone as _, Timelike, Utc};
use chrono_tz::Tz;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use swarm_domain::{ControlRoomEventKind, NightWatchCommand, NightWatchPolicy, NightWatchSchedule};

use crate::{TaskStore, TaskStoreError, insert_control_room_event};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct NightWatchConfiguration {
    enabled: bool,
    timezone: String,
    start_minute: u16,
    end_minute: u16,
}

impl NightWatchConfiguration {
    /// Invalid zones/windows are refused even when the schedule is disabled.
    #[must_use]
    pub fn new(enabled: bool, timezone: &str, start_minute: u16, end_minute: u16) -> Option<Self> {
        let zone = timezone.parse::<Tz>().ok()?;
        NightWatchSchedule::new(start_minute, end_minute).ok()?;
        Some(Self {
            enabled,
            timezone: zone.name().to_owned(),
            start_minute,
            end_minute,
        })
    }

    /// Converts a UTC instant through the configured IANA zone, not host locale.
    ///
    /// # Errors
    /// Rejects unsupported timestamps or invalid persisted configuration.
    pub fn occurrence(&self, now: i64) -> Result<Option<i64>, TaskStoreError> {
        if !self.enabled {
            return Ok(None);
        }
        let invalid = || {
            TaskStoreError::IntegrityFailure("invalid Night Watch clock or configuration".into())
        };
        let utc = DateTime::<Utc>::from_timestamp(now, 0).ok_or_else(invalid)?;
        let local = utc.with_timezone(&self.timezone.parse::<Tz>().map_err(|_| invalid())?);
        let minute = u16::try_from(local.hour() * 60 + local.minute()).map_err(|_| invalid())?;
        let window =
            NightWatchSchedule::new(self.start_minute, self.end_minute).map_err(|_| invalid())?;
        Ok(window.occurrence(i64::from(local.date_naive().num_days_from_ce()), minute))
    }

    /// The calendar day at `at` in the configured zone, whether or not Night
    /// Watch is switched on.
    ///
    /// # Errors
    /// Rejects unsupported timestamps or invalid persisted configuration.
    pub fn local_day(&self, at: i64) -> Result<chrono::NaiveDate, TaskStoreError> {
        let invalid = || {
            TaskStoreError::IntegrityFailure("invalid Night Watch clock or configuration".into())
        };
        let zone = self.timezone.parse::<Tz>().map_err(|_| invalid())?;
        Ok(DateTime::<Utc>::from_timestamp(at, 0)
            .ok_or_else(invalid)?
            .with_timezone(&zone)
            .date_naive())
    }

    /// `at` as the configured zone's clock shows it, such as "Dec 23, 7:00 PM".
    ///
    /// # Errors
    /// Rejects unsupported timestamps or invalid persisted configuration.
    pub(crate) fn local_time(&self, at: i64) -> Result<String, TaskStoreError> {
        let invalid = || {
            TaskStoreError::IntegrityFailure("invalid Night Watch clock or configuration".into())
        };
        let zone = self.timezone.parse::<Tz>().map_err(|_| invalid())?;
        Ok(DateTime::<Utc>::from_timestamp(at, 0)
            .ok_or_else(invalid)?
            .with_timezone(&zone)
            .format("%b %-d, %-I:%M %p")
            .to_string())
    }

    /// When `day` starts in the configured zone, Unix seconds. A midnight the
    /// clocks skip is taken an hour later, and one they repeat the first time.
    ///
    /// # Errors
    /// Rejects unsupported timestamps or invalid persisted configuration.
    pub(crate) fn start_of_day(&self, day: chrono::NaiveDate) -> Result<i64, TaskStoreError> {
        let invalid = || {
            TaskStoreError::IntegrityFailure("invalid Night Watch clock or configuration".into())
        };
        let zone = self.timezone.parse::<Tz>().map_err(|_| invalid())?;
        let midnight = day.and_time(chrono::NaiveTime::MIN);
        zone.from_local_datetime(&midnight)
            .earliest()
            .or_else(|| {
                zone.from_local_datetime(&(midnight + chrono::TimeDelta::hours(1)))
                    .earliest()
            })
            .map(|start| start.timestamp())
            .ok_or_else(invalid)
    }

    /// The first end of a Night Watch window after `now`, in the configured
    /// zone: when an order given with no end ends (ADR 0247). It reads the
    /// hours whether or not Night Watch is switched on, because the hours
    /// are what the operator calls the night.
    ///
    /// A local time the clocks skip that day is taken an hour later, and one
    /// they repeat is taken the first time.
    ///
    /// # Errors
    /// Rejects unsupported timestamps or invalid persisted configuration.
    pub fn next_end(&self, now: i64) -> Result<i64, TaskStoreError> {
        let invalid = || {
            TaskStoreError::IntegrityFailure("invalid Night Watch clock or configuration".into())
        };
        let zone = self.timezone.parse::<Tz>().map_err(|_| invalid())?;
        let local = DateTime::<Utc>::from_timestamp(now, 0)
            .ok_or_else(invalid)?
            .with_timezone(&zone);
        let (hour, minute) = (
            u32::from(self.end_minute / 60),
            u32::from(self.end_minute % 60),
        );
        let mut day = local.date_naive();
        for _ in 0..3 {
            let at = day.and_hms_opt(hour, minute, 0).ok_or_else(invalid)?;
            let candidate = zone.from_local_datetime(&at).earliest().or_else(|| {
                zone.from_local_datetime(&(at + chrono::TimeDelta::hours(1)))
                    .earliest()
            });
            if let Some(end) = candidate.map(|end| end.timestamp())
                && end > now
            {
                return Ok(end);
            }
            day = day.succ_opt().ok_or_else(invalid)?;
        }
        Err(invalid())
    }

    /// Whether `at` falls inside the Night Watch hours, in the configured
    /// zone, whether or not Night Watch is switched on: Queen's limits follow
    /// the hours the operator calls the night (ADR 0249).
    ///
    /// # Errors
    /// Rejects unsupported timestamps or invalid persisted configuration.
    pub fn in_hours(&self, at: i64) -> Result<bool, TaskStoreError> {
        Self {
            enabled: true,
            ..self.clone()
        }
        .occurrence(at)
        .map(|occurrence| occurrence.is_some())
    }

    /// The night's end as a person reads it, such as
    /// `07:00 America/New_York`.
    #[must_use]
    pub fn end_label(&self) -> String {
        format!(
            "{:02}:{:02} {}",
            self.end_minute / 60,
            self.end_minute % 60,
            self.timezone
        )
    }

    /// A moment in the configured zone, such as
    /// `2026-12-12 07:00 America/New_York`, or in UTC when the zone cannot be
    /// read.
    #[must_use]
    pub fn local_label(&self, at: i64) -> String {
        let Some(utc) = DateTime::<Utc>::from_timestamp(at, 0) else {
            return at.to_string();
        };
        match self.timezone.parse::<Tz>() {
            Ok(zone) => format!(
                "{} {}",
                utc.with_timezone(&zone).format("%Y-%m-%d %H:%M"),
                self.timezone
            ),
            Err(_) => utc.format("%Y-%m-%d %H:%MZ").to_string(),
        }
    }
}

pub(super) fn migrate(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    if version >= crate::NIGHT_WATCH_SCHEMA_VERSION {
        return Ok(());
    }
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS operator_night_watch (
            operator_id TEXT PRIMARY KEY REFERENCES operators(id) ON DELETE CASCADE,
            enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
            timezone TEXT NOT NULL CHECK(length(timezone) BETWEEN 1 AND 128),
            start_minute INTEGER NOT NULL CHECK(start_minute BETWEEN 0 AND 1439),
            end_minute INTEGER NOT NULL CHECK(end_minute BETWEEN 0 AND 1439),
            dismissed_occurrence INTEGER,
            CHECK(start_minute != end_minute)
        );",
    )?;
    transaction.pragma_update(None, "user_version", crate::NIGHT_WATCH_SCHEMA_VERSION)
}

/// The schedule in effect: this Hive's own, with its Apiary's hours wherever
/// the Apiary requires them (ADR 0113).
///
/// ⚠️ APPLIED HERE, WHERE PRESENCE READS IT, and only on top of a schedule this
/// Hive already has. The hours are in the Hive's own time zone, so a Hive whose
/// operator never chose one has nothing to apply them in and keeps no schedule
/// until they do; it reports the requirement as not in effect meanwhile.
pub(super) fn read(
    connection: &rusqlite::Connection,
) -> Result<Option<NightWatchConfiguration>, TaskStoreError> {
    let own = read_own(connection)?;
    Ok(match (own, required_hours(connection)?) {
        (Some(own), Some(hours)) => Some(NightWatchConfiguration {
            enabled: true,
            start_minute: hours.start_minute(),
            end_minute: hours.end_minute(),
            ..own
        }),
        (own, _) => own,
    })
}

/// The clock the operator's days go by: the zone of their Night Watch hours,
/// or UTC where none are set.
pub(crate) fn operators_clock(
    connection: &rusqlite::Connection,
) -> Result<NightWatchConfiguration, TaskStoreError> {
    Ok(
        read(connection)?.unwrap_or_else(|| NightWatchConfiguration {
            enabled: false,
            timezone: "UTC".to_owned(),
            start_minute: 0,
            end_minute: 1,
        }),
    )
}

fn required_hours(
    connection: &rusqlite::Connection,
) -> Result<Option<NightWatchSchedule>, TaskStoreError> {
    Ok(swarm_domain::required_night_watch_hours(
        &crate::apiary_policy::received_policy_settings_from(connection)?,
    ))
}

/// This Hive's operator's own schedule, before any Apiary requirement.
/// The operator's own Night Watch settings, read inside a caller's transaction.
pub(crate) fn own_configuration(
    connection: &rusqlite::Connection,
) -> Result<Option<NightWatchConfiguration>, TaskStoreError> {
    read_own(connection)
}

fn read_own(
    connection: &rusqlite::Connection,
) -> Result<Option<NightWatchConfiguration>, TaskStoreError> {
    let operator = crate::presence::local_operator_id(connection)?;
    let config = connection.query_row(
        "SELECT enabled, timezone, start_minute, end_minute FROM operator_night_watch WHERE operator_id = ?1",
        [operator.to_string()],
        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, String>(1)?, row.get::<_, u16>(2)?, row.get::<_, u16>(3)?)),
    ).optional()?;
    config
        .map(|(enabled, zone, start, end)| {
            NightWatchConfiguration::new(enabled, &zone, start, end).ok_or_else(|| {
                TaskStoreError::IntegrityFailure("invalid stored Night Watch configuration".into())
            })
        })
        .transpose()
}

impl TaskStore {
    /// The schedule in effect. No configuration means no schedule, never an
    /// invented default bedtime.
    ///
    /// # Errors
    /// Returns persistence or configuration integrity errors.
    pub fn night_watch_configuration(
        &self,
    ) -> Result<Option<NightWatchConfiguration>, TaskStoreError> {
        let connection = self.connection()?;
        read(&connection)
    }

    /// The Night Watch hours this Hive's Apiary requires, if any.
    ///
    /// # Errors
    /// Returns persistence or stored-policy integrity errors.
    pub fn required_night_watch_hours(&self) -> Result<Option<NightWatchSchedule>, TaskStoreError> {
        required_hours(&*self.connection()?)
    }

    /// Whether this Hive has a time zone to run Night Watch in, which is what
    /// an Apiary's required hours need before they can be put into effect.
    ///
    /// # Errors
    /// Returns persistence or configuration integrity errors.
    pub fn has_night_watch_time_zone(&self) -> Result<bool, TaskStoreError> {
        Ok(read_own(&*self.connection()?)?.is_some())
    }

    /// Saves validated settings without turning them into a provider permission.
    ///
    /// # Errors
    /// Refuses turning off or moving hours this Hive's Apiary requires (ADR
    /// 0113); its time zone stays the operator's to change. Returns persistence
    /// errors; settings and their event commit atomically.
    pub fn set_night_watch_configuration(
        &self,
        config: &NightWatchConfiguration,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let own_before = read_own(&transaction)?;
        let config = &match required_hours(&transaction)? {
            None => config.clone(),
            Some(hours) => {
                if !config.enabled
                    || config.start_minute != hours.start_minute()
                    || config.end_minute != hours.end_minute()
                {
                    return Err(TaskStoreError::SetByApiary(
                        "your Apiary sets this Hive's Night Watch hours; only its Keeper can change them, and the time zone is still yours to choose"
                            .to_owned(),
                    ));
                }
                // The time zone is theirs; the hours they chose before the
                // Apiary required its own stay underneath for when it stops.
                match own_before.clone() {
                    Some(own) => NightWatchConfiguration {
                        timezone: config.timezone.clone(),
                        ..own
                    },
                    None => config.clone(),
                }
            }
        };
        if own_before.as_ref() == Some(config) {
            return Ok(false);
        }
        let operator = crate::presence::local_operator_id(&transaction)?;
        transaction.execute(
            "INSERT INTO operator_night_watch (operator_id, enabled, timezone, start_minute, end_minute)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(operator_id) DO UPDATE SET enabled = excluded.enabled, timezone = excluded.timezone,
                 start_minute = excluded.start_minute, end_minute = excluded.end_minute",
            params![operator.to_string(), config.enabled, config.timezone, config.start_minute, config.end_minute],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::PresenceChanged)?;
        transaction.commit()?;
        Ok(true)
    }
}

pub(super) fn scheduled_active(
    connection: &rusqlite::Connection,
    now: i64,
) -> Result<bool, TaskStoreError> {
    let Some(config) = read(connection)? else {
        return Ok(false);
    };
    let operator = crate::presence::local_operator_id(connection)?;
    let dismissed_occurrence = connection.query_row(
        "SELECT dismissed_occurrence FROM operator_night_watch WHERE operator_id = ?1",
        [operator.to_string()],
        |row| row.get(0),
    )?;
    Ok(NightWatchPolicy {
        manual: false,
        dismissed_occurrence,
    }
    .is_active(config.occurrence(now)?))
}

pub(super) fn dismiss_current(
    connection: &rusqlite::Connection,
    now: i64,
) -> Result<(), TaskStoreError> {
    let Some(config) = read(connection)? else {
        return Ok(());
    };
    let operator = crate::presence::local_operator_id(connection)?;
    let dismissed_occurrence = connection.query_row(
        "SELECT dismissed_occurrence FROM operator_night_watch WHERE operator_id = ?1",
        [operator.to_string()],
        |row| row.get(0),
    )?;
    let next = NightWatchPolicy {
        manual: false,
        dismissed_occurrence,
    }
    .transition(NightWatchCommand::DesktopReturn, config.occurrence(now)?);
    connection.execute(
        "UPDATE operator_night_watch SET dismissed_occurrence = ?2 WHERE operator_id = ?1",
        params![operator.to_string(), next.dismissed_occurrence],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instant(value: &str) -> i64 {
        DateTime::parse_from_rfc3339(value).unwrap().timestamp()
    }

    /// A day starts at the operator's midnight, and the days the clocks change
    /// are an hour shorter or longer. Havana skips midnight itself.
    #[test]
    fn a_day_starts_at_midnight_on_the_operators_clock() {
        let hours = |zone: &str, day: &str| {
            let clock = NightWatchConfiguration::new(false, zone, 0, 1).unwrap();
            let day = day.parse::<chrono::NaiveDate>().unwrap();
            let start = clock.start_of_day(day).unwrap();
            assert_eq!(clock.local_day(start).unwrap(), day);
            (clock.start_of_day(day.succ_opt().unwrap()).unwrap() - start) / 3600
        };
        assert_eq!(hours("America/New_York", "2026-12-12"), 24);
        assert_eq!(hours("America/New_York", "2026-03-08"), 23);
        assert_eq!(hours("America/New_York", "2026-11-01"), 25);
        assert_eq!(hours("America/Havana", "2026-03-08"), 23);
    }

    #[test]
    fn named_zone_handles_both_dst_transitions_without_server_locale() {
        let config =
            NightWatchConfiguration::new(true, "America/New_York", 22 * 60, 7 * 60).unwrap();
        for dates in [
            [
                "2026-03-08T06:59:00Z",
                "2026-03-08T07:00:00Z",
                "2026-03-08T10:59:00Z",
                "2026-03-08T11:00:00Z",
            ],
            [
                "2026-11-01T05:59:00Z",
                "2026-11-01T06:00:00Z",
                "2026-11-01T11:59:00Z",
                "2026-11-01T12:00:00Z",
            ],
        ] {
            let occurrence = config.occurrence(instant(dates[0])).unwrap();
            assert!(occurrence.is_some());
            assert_eq!(config.occurrence(instant(dates[1])).unwrap(), occurrence);
            assert_eq!(config.occurrence(instant(dates[2])).unwrap(), occurrence);
            assert_eq!(config.occurrence(instant(dates[3])).unwrap(), None);
        }
        assert!(config.occurrence(i64::MAX).is_err());
        assert!(NightWatchConfiguration::new(true, "not/a-zone", 0, 60).is_none());
    }

    #[test]
    fn schedule_return_is_atomic_and_heartbeats_or_mobile_cannot_end_it() {
        use swarm_domain::{
            PresenceDeviceClass as Class, PresenceDeviceId, PresenceMode,
            PresenceObservationState as State, PresenceSource,
        };
        let store = TaskStore::in_memory().unwrap();
        let config = NightWatchConfiguration::new(true, "UTC", 1_320, 420).unwrap();
        store.set_night_watch_configuration(&config).unwrap();
        let now = instant("2026-09-03T23:00:00Z");
        assert_eq!(
            store.operator_presence(now).unwrap().source,
            PresenceSource::Scheduled
        );
        let desktop = PresenceDeviceId::new();
        let heartbeat = store
            .record_presence_observation(desktop, Class::Desktop, State::Active, now)
            .unwrap();
        assert_eq!(heartbeat.presence.mode, PresenceMode::NightWatch);
        let mobile = store
            .record_presence_observation_with_return(
                PresenceDeviceId::new(),
                Class::Mobile,
                State::Active,
                true,
                now,
            )
            .unwrap();
        assert_eq!(mobile.presence.mode, PresenceMode::NightWatch);
        let returned = store
            .record_presence_observation_with_return(
                desktop,
                Class::Desktop,
                State::Active,
                true,
                now + 1,
            )
            .unwrap();
        assert!(returned.changed);
        assert_eq!(returned.presence.mode, PresenceMode::AtHive);
        assert_eq!(returned.presence.manual_mode, None);
        assert_ne!(
            store.operator_presence(now + 600).unwrap().mode,
            PresenceMode::NightWatch
        );
        assert_eq!(
            store.operator_presence(now + 86_400).unwrap().source,
            PresenceSource::Scheduled
        );
        store.set_manual_presence(None, now + 2).unwrap();
        assert_eq!(
            store.operator_presence(now + 2).unwrap().source,
            PresenceSource::Scheduled
        );
    }

    /// The operator turned it on from a phone, opened Settings on the desktop,
    /// and it was off (2026-12-31, ADR 0357).
    #[test]
    fn a_night_watch_turned_on_by_hand_outlasts_a_desktop_return() {
        use swarm_domain::{
            PresenceDeviceClass, PresenceDeviceId, PresenceMode, PresenceObservationState,
            PresenceSource,
        };
        let store = TaskStore::in_memory().unwrap();
        let now = instant("2026-09-03T12:00:00Z");
        store
            .set_manual_presence(Some(PresenceMode::NightWatch), now)
            .unwrap();
        let desktop = PresenceDeviceId::new();
        let returned = store
            .record_presence_observation_with_return(
                desktop,
                PresenceDeviceClass::Desktop,
                PresenceObservationState::Active,
                true,
                now + 1,
            )
            .unwrap();
        assert!(!returned.changed);
        assert_eq!(returned.presence.mode, PresenceMode::NightWatch);
        assert_eq!(returned.presence.source, PresenceSource::Manual);

        let off = store.set_manual_presence(None, now + 2).unwrap();
        assert_eq!(off.presence.mode, PresenceMode::AtHive);
    }

    #[test]
    fn configuration_survives_reopen_and_repeated_save_does_not_emit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("night-watch.sqlite3");
        let config =
            NightWatchConfiguration::new(true, "America/New_York", 22 * 60, 7 * 60).unwrap();
        {
            let store = TaskStore::open(&path).unwrap();
            assert_eq!(store.night_watch_configuration().unwrap(), None);
            assert!(store.set_night_watch_configuration(&config).unwrap());
            let cursor = store.list_control_room_events(0).unwrap().next_cursor;
            assert!(!store.set_night_watch_configuration(&config).unwrap());
            assert!(
                store
                    .list_control_room_events(cursor)
                    .unwrap()
                    .events
                    .is_empty()
            );
        }
        assert_eq!(
            TaskStore::open(&path)
                .unwrap()
                .night_watch_configuration()
                .unwrap(),
            Some(config)
        );
    }

    #[test]
    fn configuration_event_failure_rolls_back_the_setting() {
        let store = TaskStore::in_memory().unwrap();
        let config = NightWatchConfiguration::new(true, "UTC", 1_320, 420).unwrap();
        store
            .connection()
            .unwrap()
            .execute_batch(
                "CREATE TEMP TRIGGER reject_presence_event BEFORE INSERT ON control_room_events
             BEGIN SELECT RAISE(ABORT, 'injected event failure'); END;",
            )
            .unwrap();
        assert!(store.set_night_watch_configuration(&config).is_err());
        assert_eq!(store.night_watch_configuration().unwrap(), None);
    }

    #[test]
    fn upgrading_previous_schema_preserves_manual_presence_without_enabling_schedule() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("upgrade.sqlite3");
        {
            let store = TaskStore::open(&path).unwrap();
            store
                .set_manual_presence(Some(swarm_domain::PresenceMode::NightWatch), 100)
                .unwrap();
            let connection = store.connection().unwrap();
            connection
                .execute_batch("DROP TABLE operator_night_watch;")
                .unwrap();
            connection
                .pragma_update(
                    None,
                    "user_version",
                    crate::TERMINAL_CONTROL_PROJECTION_SCHEMA_VERSION,
                )
                .unwrap();
        }
        let upgraded = TaskStore::open(&path).unwrap();
        assert_eq!(upgraded.night_watch_configuration().unwrap(), None);
        assert_eq!(
            upgraded.operator_presence(101).unwrap().manual_mode,
            Some(swarm_domain::PresenceMode::NightWatch)
        );
        assert_eq!(
            upgraded.schema_version().unwrap(),
            crate::CURRENT_SCHEMA_VERSION
        );
    }
}
