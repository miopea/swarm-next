//! What each device was last shown, so it can be taken down once it is handled
//! and is not sent a second time (ADR 0362).

use rusqlite::{Connection, OptionalExtension, params};
use swarm_domain::PresenceDeviceId;

use std::str::FromStr;

use super::{NotificationDeliveryFailure, TaskStore, TaskStoreError};

const MAX_CLEAR_CLAIMS: i64 = 8;
const MAX_CLEAR_ATTEMPTS: i64 = 5;
/// How long a clear that could not be sent waits before it is tried again.
const CLEAR_RETRY_SECONDS: i64 = 60;

/// One notification to take down on one device.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationClear {
    pub subscription_id: PresenceDeviceId,
    pub endpoint: String,
    pub p256dh: Vec<u8>,
    pub auth: Vec<u8>,
    pub subject_key: String,
}

/// Records that a claimed delivery reached its device. Runs before the queue
/// row is removed, and ignores the operator's own test notification.
pub(super) fn record_shown(
    connection: &Connection,
    delivery_id: i64,
    subscription_id: PresenceDeviceId,
) -> Result<(), TaskStoreError> {
    connection.execute(
        "INSERT INTO notifications_shown (subject_key, subscription_id, shown_at)
         SELECT subject_key, subscription_id, created_at FROM notification_deliveries
         WHERE id = ?1 AND subscription_id = ?2 AND state = 'dispatching' AND kind <> 'test'
         ON CONFLICT(subject_key, subscription_id) DO UPDATE SET
             shown_at = excluded.shown_at, closed = 0, attempts = 0, available_at = 0",
        params![delivery_id, subscription_id.to_string()],
    )?;
    Ok(())
}

impl TaskStore {
    /// Records that a device no longer shows one notification, or any of them.
    ///
    /// The row stays while its item waits, so a notification the operator
    /// closed is not sent again for the same item.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn record_notifications_closed(
        &self,
        endpoint: &str,
        subject_key: Option<&str>,
    ) -> Result<usize, TaskStoreError> {
        Ok(self.connection()?.execute(
            "UPDATE notifications_shown SET closed = 1
             WHERE closed = 0 AND (?2 IS NULL OR subject_key = ?2)
               AND subscription_id IN (
                   SELECT device_id FROM notification_subscriptions WHERE endpoint = ?1)",
            params![endpoint, subject_key],
        )?)
    }

    /// Claims a bounded batch of notifications whose item no longer waits on
    /// the operator, wherever it was handled.
    ///
    /// Each claim counts as an attempt and sets when the next may be, so one
    /// lost to a restart is tried again and none is tried without end.
    ///
    /// # Errors
    /// Returns persistence or integrity failures.
    pub fn claim_notification_clears(
        &self,
        now: i64,
    ) -> Result<Vec<NotificationClear>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let any: Option<i64> = transaction
            .query_row("SELECT 1 FROM notifications_shown LIMIT 1", [], |row| {
                row.get(0)
            })
            .optional()?;
        if any.is_none() {
            return Ok(Vec::new());
        }
        let live: Vec<String> = crate::attention::needs_you_subjects(&transaction, now)?
            .into_iter()
            .map(|subject| subject.subject_key)
            .collect();
        let live = serde_json::to_string(&live)
            .map_err(|error| TaskStoreError::IntegrityFailure(error.to_string()))?;
        transaction.execute(
            "DELETE FROM notifications_shown
             WHERE (closed = 1 OR attempts >= ?2)
               AND subject_key NOT IN (SELECT value FROM json_each(?1))",
            params![live, MAX_CLEAR_ATTEMPTS],
        )?;
        let clears = transaction
            .prepare(
                "SELECT s.device_id, s.endpoint, s.p256dh, s.auth, n.subject_key
                 FROM notifications_shown n
                 JOIN notification_subscriptions s ON s.device_id = n.subscription_id
                 WHERE n.closed = 0 AND n.available_at <= ?2
                   AND n.subject_key NOT IN (SELECT value FROM json_each(?1))
                 ORDER BY n.shown_at, n.subject_key, s.device_id LIMIT ?3",
            )?
            .query_map(params![live, now, MAX_CLEAR_CLAIMS], |row| {
                Ok(NotificationClear {
                    subscription_id: PresenceDeviceId::from_str(&row.get::<_, String>(0)?)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?,
                    endpoint: row.get(1)?,
                    p256dh: row.get(2)?,
                    auth: row.get(3)?,
                    subject_key: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for clear in &clears {
            transaction.execute(
                "UPDATE notifications_shown SET attempts = attempts + 1, available_at = ?3
                 WHERE subject_key = ?1 AND subscription_id = ?2",
                params![
                    clear.subject_key,
                    clear.subscription_id.to_string(),
                    now.saturating_add(CLEAR_RETRY_SECONDS)
                ],
            )?;
        }
        transaction.commit()?;
        Ok(clears)
    }

    /// Settles one claimed clear. One that may still get through stays for
    /// its next attempt.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn finish_notification_clear(
        &self,
        clear: &NotificationClear,
        failure: Option<NotificationDeliveryFailure>,
    ) -> Result<(), TaskStoreError> {
        match failure {
            Some(NotificationDeliveryFailure::Retryable) => {}
            Some(NotificationDeliveryFailure::Gone) => {
                self.remove_notification_subscription(clear.subscription_id)?;
            }
            None | Some(NotificationDeliveryFailure::Permanent) => {
                self.connection()?.execute(
                    "DELETE FROM notifications_shown
                     WHERE subject_key = ?1 AND subscription_id = ?2",
                    params![clear.subject_key, clear.subscription_id.to_string()],
                )?;
            }
        }
        Ok(())
    }
}

pub(super) fn migrate_notifications_shown(
    transaction: &rusqlite::Transaction<'_>,
    marker: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS notifications_shown (
             subject_key TEXT NOT NULL,
             subscription_id TEXT NOT NULL
                 REFERENCES notification_subscriptions(device_id) ON DELETE CASCADE,
             shown_at INTEGER NOT NULL,
             closed INTEGER NOT NULL DEFAULT 0 CHECK (closed IN (0, 1)),
             attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
             available_at INTEGER NOT NULL DEFAULT 0,
             PRIMARY KEY (subject_key, subscription_id)
         );
         PRAGMA user_version = {marker};"
    ))
}
