//! The plan's usage over time: one row for each new high of each limit window
//! (ADR 0365).
//!
//! A row is written when the percentage reaches a new high, and its last-read
//! time moves at most every five minutes, so a week is at most a hundred rows
//! for each window and account. A lower reading in the same window is another
//! session lagging behind, and is not kept.
//!
//! The account is kept as a digest: it only has to tell two accounts apart.
use std::fmt::Write as _;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use swarm_domain::{PlanMark, PlanPeriod, PlanWindow};

use super::{TaskStore, TaskStoreError};

/// How often an unchanged reading moves its row's last-read time.
const REREAD_SECONDS: i64 = 300;
/// Two reset times nearer than this are the same window's.
const SAME_RESET_SECONDS: i64 = 1_800;
/// How long after its reset a window's rows are kept.
const KEEP_SECONDS: i64 = 35 * 86_400;

/// One reading of one window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlanUsageReading<'a> {
    pub window: PlanWindow,
    /// The signed-in account, where the reading named one.
    pub account: Option<&'a str>,
    pub used_percent: u8,
    pub resets_at: i64,
    pub read_at: i64,
}

const fn window_name(window: PlanWindow) -> &'static str {
    match window {
        PlanWindow::FiveHour => "five_hour",
        PlanWindow::SevenDay => "seven_day",
    }
}

fn account_key(account: Option<&str>) -> String {
    let Some(account) = account else {
        return String::new();
    };
    let digest = Sha256::digest(account.trim().to_lowercase().as_bytes());
    digest.iter().take(16).fold(String::new(), |mut key, byte| {
        let _ = write!(key, "{byte:02x}");
        key
    })
}

pub(super) fn migrate_plan_usage_marks(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS plan_usage_marks (
             window TEXT NOT NULL CHECK (window IN ('five_hour', 'seven_day')),
             account_key TEXT NOT NULL,
             resets_at INTEGER NOT NULL,
             used_percent INTEGER NOT NULL CHECK (used_percent BETWEEN 0 AND 100),
             first_read_at INTEGER NOT NULL,
             last_read_at INTEGER NOT NULL CHECK (last_read_at >= first_read_at),
             PRIMARY KEY (window, account_key, resets_at, used_percent)
         );",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// The period a reading belongs to, by the reset time it is kept under, with
/// its highest mark.
fn highest(
    connection: &Connection,
    reading: PlanUsageReading<'_>,
    account: &str,
) -> rusqlite::Result<Option<(i64, PlanMark)>> {
    connection
        .query_row(
            "SELECT resets_at, used_percent, first_read_at, last_read_at FROM plan_usage_marks
             WHERE window = ?1 AND account_key = ?2 AND resets_at BETWEEN ?3 - ?4 AND ?3 + ?4
             ORDER BY used_percent DESC LIMIT 1",
            params![
                window_name(reading.window),
                account,
                reading.resets_at,
                SAME_RESET_SECONDS
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    PlanMark {
                        used_percent: row.get(1)?,
                        first_read_at: row.get(2)?,
                        last_read_at: row.get(3)?,
                    },
                ))
            },
        )
        .optional()
}

impl TaskStore {
    /// Keeps a reading when it is a new high, or when the high was last read a
    /// while ago.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn record_plan_usage(&self, reading: PlanUsageReading<'_>) -> Result<(), TaskStoreError> {
        let account = account_key(reading.account);
        let mut connection = self.connection()?;
        let held = highest(&connection, reading, &account)?;
        if let Some((resets_at, high)) = held
            && reading.used_percent <= high.used_percent
        {
            if reading.used_percent == high.used_percent
                && reading.read_at - high.last_read_at >= REREAD_SECONDS
            {
                connection.execute(
                    "UPDATE plan_usage_marks SET last_read_at = ?5
                     WHERE window = ?1 AND account_key = ?2 AND resets_at = ?3
                       AND used_percent = ?4",
                    params![
                        window_name(reading.window),
                        account,
                        resets_at,
                        high.used_percent,
                        reading.read_at
                    ],
                )?;
            }
            return Ok(());
        }
        // An older reading that arrives late cannot come before the mark it
        // follows.
        let read_at = held.map_or(reading.read_at, |(_, high)| {
            reading.read_at.max(high.last_read_at)
        });
        let transaction = connection.transaction()?;
        transaction.execute(
            "INSERT OR IGNORE INTO plan_usage_marks
                 (window, account_key, resets_at, used_percent, first_read_at, last_read_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![
                window_name(reading.window),
                account,
                held.map_or(reading.resets_at, |(resets_at, _)| resets_at),
                reading.used_percent,
                read_at
            ],
        )?;
        transaction.execute(
            "DELETE FROM plan_usage_marks WHERE resets_at < ?1",
            [reading.read_at - KEEP_SECONDS],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// The window read last, of whichever account that was. Nothing once it
    /// has reset: what came before the reset is another period.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn current_plan_period(
        &self,
        window: PlanWindow,
        now: i64,
    ) -> Result<Option<PlanPeriod>, TaskStoreError> {
        let connection = self.connection()?;
        let name = window_name(window);
        let newest: Option<(String, i64)> = connection
            .query_row(
                "SELECT account_key, resets_at FROM plan_usage_marks
                 WHERE window = ?1 ORDER BY last_read_at DESC, rowid DESC LIMIT 1",
                [name],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((account, resets_at)) = newest.filter(|(_, resets_at)| *resets_at > now) else {
            return Ok(None);
        };
        let marks = connection
            .prepare(
                "SELECT used_percent, first_read_at, last_read_at FROM plan_usage_marks
                 WHERE window = ?1 AND account_key = ?2 AND resets_at = ?3
                 ORDER BY used_percent",
            )?
            .query_map(params![name, account, resets_at], |row| {
                Ok(PlanMark {
                    used_percent: row.get(0)?,
                    first_read_at: row.get(1)?,
                    last_read_at: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(PlanPeriod {
            window,
            resets_at,
            marks,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_domain::PlanOutlook;

    const HOUR: i64 = 3_600;
    const T: i64 = 500_000 * HOUR;
    const RESET: i64 = T + 72 * HOUR;

    fn read(store: &TaskStore, account: &str, used_percent: u8, resets_at: i64, read_at: i64) {
        store
            .record_plan_usage(PlanUsageReading {
                window: PlanWindow::SevenDay,
                account: Some(account),
                used_percent,
                resets_at,
                read_at,
            })
            .unwrap();
    }

    fn percents(store: &TaskStore, now: i64) -> Vec<u8> {
        store
            .current_plan_period(PlanWindow::SevenDay, now)
            .unwrap()
            .map(|period| period.marks.iter().map(|mark| mark.used_percent).collect())
            .unwrap_or_default()
    }

    #[test]
    fn only_a_new_high_is_kept_and_a_lagging_session_is_not_use() {
        let store = TaskStore::in_memory().unwrap();
        for (used, at) in [(88, 0), (89, 4), (88, 15), (89, 18), (89, 200), (90, 400)] {
            read(&store, "a@example.com", used, RESET, T + at);
        }
        // A reset time a few seconds off is the same week.
        read(&store, "a@example.com", 91, RESET + 7, T + 500);
        assert_eq!(percents(&store, T + 500), [88, 89, 90, 91]);
    }

    #[test]
    fn an_unchanged_reading_moves_its_time_every_five_minutes() {
        let store = TaskStore::in_memory().unwrap();
        for at in [0, 100, 299, 300, 400] {
            read(&store, "a@example.com", 50, RESET, T + at);
        }
        let period = store
            .current_plan_period(PlanWindow::SevenDay, T + 400)
            .unwrap()
            .unwrap();
        assert_eq!(
            period.marks,
            [PlanMark {
                used_percent: 50,
                first_read_at: T,
                last_read_at: T + 300
            }]
        );
    }

    #[test]
    fn a_reset_starts_over_and_the_week_before_is_not_joined() {
        let store = TaskStore::in_memory().unwrap();
        read(&store, "a@example.com", 90, RESET, RESET - 2 * HOUR);
        read(&store, "a@example.com", 97, RESET, RESET - 60);
        assert!(percents(&store, RESET).is_empty(), "nothing read since");
        let next = RESET + 7 * 24 * HOUR;
        read(&store, "a@example.com", 1, next, RESET + HOUR);
        read(&store, "a@example.com", 3, next, RESET + 2 * HOUR);
        assert_eq!(percents(&store, RESET + 2 * HOUR), [1, 3]);
        let hours = store
            .current_plan_period(PlanWindow::SevenDay, RESET + 2 * HOUR)
            .unwrap()
            .unwrap()
            .hours();
        let total: f64 = hours.iter().map(|hour| hour.points).sum();
        assert!((total - 3.0).abs() < 0.15, "{hours:?}");
    }

    #[test]
    fn another_account_is_another_line_and_going_back_picks_up_the_first() {
        let store = TaskStore::in_memory().unwrap();
        read(&store, "a@example.com", 80, RESET, T);
        read(&store, "a@example.com", 82, RESET, T + HOUR);
        // The same reset, so only the account tells them apart.
        read(&store, "b@example.com", 5, RESET, T + 2 * HOUR);
        assert_eq!(percents(&store, T + 2 * HOUR), [5]);
        let period = store
            .current_plan_period(PlanWindow::SevenDay, T + 2 * HOUR)
            .unwrap()
            .unwrap();
        assert_eq!(
            period.outlook(T + 2 * HOUR),
            PlanOutlook::TooFewReadings,
            "the first account's pace is not the second's"
        );
        read(&store, "A@example.com", 83, RESET, T + 3 * HOUR);
        assert_eq!(percents(&store, T + 3 * HOUR), [80, 82, 83]);
        let kept: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT group_concat(account_key) FROM plan_usage_marks",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!kept.contains("example"), "the address is not written down");
    }

    #[test]
    fn a_gap_in_the_readings_is_spread_and_old_weeks_go() {
        let store = TaskStore::in_memory().unwrap();
        read(&store, "a@example.com", 20, RESET, T);
        read(&store, "a@example.com", 26, RESET, T + 3 * HOUR);
        let hours = store
            .current_plan_period(PlanWindow::SevenDay, T + 3 * HOUR)
            .unwrap()
            .unwrap()
            .hours();
        assert!(hours[..3].iter().all(|hour| hour.spread), "{hours:?}");
        let later = RESET + KEEP_SECONDS + HOUR;
        read(&store, "a@example.com", 1, later + 72 * HOUR, later);
        let kept: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM plan_usage_marks", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(kept, 1);
    }
}
