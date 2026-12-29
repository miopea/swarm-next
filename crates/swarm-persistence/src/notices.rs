//! Read-later notices (ADR 0209): bounded, private, and never a wait.
use std::str::FromStr;

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{
    NOTICE_BODY_MAX_BYTES, NOTICE_TITLE_MAX_CHARS, Notice, NoticeId, NoticeList, NoticeProblem,
    NoticeRefusal, TaskId, WorkerId, validate_notice,
};

use crate::{TaskStore, TaskStoreError};

const MAX_RETAINED: u32 = 1_000;
const RETENTION_DAYS: u32 = 90;
const RETENTION_SECONDS: i64 = RETENTION_DAYS as i64 * 86_400;
/// The most one read returns.
const MAX_READ: u32 = 200;
/// Whether `notice` says something broke and was not undone, and whether that
/// is over (ADR 0345): 1 while it is open, 0 once it is over, NULL otherwise.
///
/// ⚠️ A CLOSED TASK ENDS ONLY WHAT WAS SAID BEFORE IT CLOSED. On 2026-12-22 a
/// worker reported a failed undo five minutes after its task completed. Nothing
/// later on that task would end it, so reading it does.
const PROBLEM: &str = "CASE WHEN EXISTS (
         SELECT 1 FROM queen_undos failed
         WHERE failed.task_id = notice.task_id AND failed.reported_at = notice.posted_at
           AND failed.undone = 0 AND failed.broke IS NOT NULL
           AND notice.title LIKE 'Not undone: %')
     THEN NOT (
         EXISTS (SELECT 1 FROM queen_undos later
                 WHERE later.task_id = notice.task_id AND later.undone = 1
                   AND later.reported_at > notice.posted_at)
         OR task.removed_at IS NOT NULL
         OR (task.state IN ('completed', 'abandoned')
             AND (notice.read_at IS NOT NULL
                  OR EXISTS (SELECT 1 FROM task_activity closed
                             WHERE closed.task_id = task.id
                               AND closed.to_state IN ('completed', 'abandoned')
                               AND closed.occurred_at >= notice.posted_at))))
     END";

pub(super) fn migrate(tx: &Transaction<'_>, version: i64) -> rusqlite::Result<()> {
    tx.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS notices (
            id TEXT PRIMARY KEY CHECK(length(id) = 36),
            title TEXT NOT NULL CHECK(length(title) BETWEEN 1 AND {NOTICE_TITLE_MAX_CHARS}),
            body TEXT NOT NULL CHECK(length(CAST(body AS BLOB)) BETWEEN 1 AND {NOTICE_BODY_MAX_BYTES}),
            task_id TEXT CHECK(task_id IS NULL OR length(task_id) = 36),
            posted_by TEXT NOT NULL CHECK(length(posted_by) = 36),
            posted_at INTEGER NOT NULL CHECK(posted_at >= 0),
            read_at INTEGER CHECK(read_at IS NULL OR read_at >= posted_at)
        );
        CREATE INDEX IF NOT EXISTS notices_posted ON notices(posted_at, id);"
    ))?;
    tx.pragma_update(None, "user_version", version)
}

fn prune(tx: &Transaction<'_>, now: i64) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM notices WHERE posted_at < ?1",
        [now.saturating_sub(RETENTION_SECONDS)],
    )?;
    tx.execute(
        "DELETE FROM notices WHERE id IN (
            SELECT id FROM notices ORDER BY posted_at DESC, id DESC LIMIT -1 OFFSET ?1)",
        [MAX_RETAINED],
    )?;
    Ok(())
}

/// Stores a notice whose text `validate_notice` accepts, inside the caller's
/// transaction, and prunes past the bounds.
pub(crate) fn insert(
    tx: &Transaction<'_>,
    posted_by: &str,
    title: &str,
    body: &str,
    task_id: Option<TaskId>,
    now: i64,
) -> Result<NoticeId, TaskStoreError> {
    let id = NoticeId::new();
    tx.execute(
        "INSERT INTO notices(id,title,body,task_id,posted_by,posted_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            id.to_string(),
            title.trim(),
            body,
            task_id.map(|task| task.to_string()),
            posted_by,
            now.max(0)
        ],
    )?;
    prune(tx, now)?;
    Ok(id)
}

/// What marking a notice read found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeRead {
    Marked,
    AlreadyRead,
    Missing,
}

fn parsed<T: FromStr>(value: &str) -> rusqlite::Result<T> {
    T::from_str(value).map_err(|_| rusqlite::Error::InvalidQuery)
}

impl TaskStore {
    /// Posts a notice for the operator to read. Nothing waits on it.
    ///
    /// # Errors
    /// The outer error is persistence; the inner one is text the notice
    /// cannot carry, refused before anything is stored.
    pub fn post_notice(
        &self,
        posted_by: WorkerId,
        title: &str,
        body: &str,
        task_id: Option<TaskId>,
        now: i64,
    ) -> Result<Result<NoticeId, NoticeRefusal>, TaskStoreError> {
        if let Err(refusal) = validate_notice(title, body) {
            return Ok(Err(refusal));
        }
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let id = insert(&tx, &posted_by.to_string(), title, body, task_id, now)?;
        tx.commit()?;
        Ok(Ok(id))
    }

    /// The newest notices, at most 200, with how many are unread. A problem
    /// that is not over comes first, however old (ADR 0345).
    ///
    /// # Errors
    /// Returns invalid clocks, persistence failures, or stored ids that do
    /// not parse.
    pub fn notices(&self, now: i64, limit: u32) -> Result<NoticeList, TaskStoreError> {
        if now < 0 {
            return Err(rusqlite::Error::InvalidQuery.into());
        }
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        prune(&tx, now)?;
        let (retained_count, unread_count): (u32, u32) = tx.query_row(
            "SELECT COUNT(*), COUNT(*) FILTER (WHERE read_at IS NULL) FROM notices",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let notices = {
            let mut statement = tx.prepare(&format!(
                "SELECT notice.id, notice.title, notice.body, notice.task_id, task.title,
                        notice.posted_by, worker.name, notice.posted_at, notice.read_at,
                        {PROBLEM} AS problem
                 FROM notices notice
                 LEFT JOIN tasks task ON task.id = notice.task_id
                 LEFT JOIN worker_profiles worker ON worker.id = notice.posted_by
                 ORDER BY COALESCE(problem, 0) DESC, notice.posted_at DESC, notice.id DESC
                 LIMIT ?1"
            ))?;
            let rows = statement.query_map([limit.min(MAX_READ)], |row| {
                Ok(Notice {
                    id: parsed(&row.get::<_, String>(0)?)?,
                    title: row.get(1)?,
                    body: row.get(2)?,
                    task_id: row
                        .get::<_, Option<String>>(3)?
                        .map(|task| parsed(&task))
                        .transpose()?,
                    task_title: row.get(4)?,
                    posted_by: parsed(&row.get::<_, String>(5)?)?,
                    posted_by_name: row.get(6)?,
                    posted_at: row.get(7)?,
                    read_at: row.get(8)?,
                    problem: row.get::<_, Option<bool>>(9)?.map(|open| {
                        if open {
                            NoticeProblem::Open
                        } else {
                            NoticeProblem::Over
                        }
                    }),
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        tx.commit()?;
        Ok(NoticeList {
            notices,
            unread_count,
            retained_count,
            max_retained: MAX_RETAINED,
            retention_days: RETENTION_DAYS,
        })
    }

    /// Marks one notice read. Marking it again changes nothing.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn mark_notice_read(&self, id: NoticeId, now: i64) -> Result<NoticeRead, TaskStoreError> {
        let connection = self.connection()?;
        let posted_at: Option<Option<i64>> = connection
            .query_row(
                "SELECT read_at FROM notices WHERE id = ?1",
                [id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(match posted_at {
            None => NoticeRead::Missing,
            Some(Some(_)) => NoticeRead::AlreadyRead,
            Some(None) => {
                // A clock that stepped back never puts the read before the post.
                let marked = connection.execute(
                    "UPDATE notices SET read_at = max(?2, posted_at) WHERE id = ?1 AND read_at IS NULL",
                    params![id.to_string(), now],
                )?;
                if marked == 1 {
                    NoticeRead::Marked
                } else {
                    NoticeRead::AlreadyRead
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_domain::ProviderKind;

    fn poster(store: &TaskStore) -> WorkerId {
        store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap()
            .id
    }

    #[test]
    fn a_posted_notice_is_read_with_its_poster_and_task_and_marked_read_once() {
        let store = TaskStore::in_memory().unwrap();
        let worker = poster(&store);
        let task = store
            .create_task("Proof the German strings", "/workspace/petal")
            .unwrap();
        let first = store
            .post_notice(
                worker,
                "Proofing digest",
                "Two values flagged.",
                Some(task.id),
                1_000,
            )
            .unwrap()
            .unwrap();
        let second = store
            .post_notice(worker, " Heads-up ", "No task.", None, 1_001)
            .unwrap()
            .unwrap();
        let list = store.notices(1_002, 100).unwrap();
        assert_eq!((list.retained_count, list.unread_count), (2, 2));
        assert_eq!(list.notices[0].id, second, "newest first");
        assert_eq!(list.notices[0].title, "Heads-up", "the title is trimmed");
        assert_eq!(list.notices[0].task_id, None);
        let digest = &list.notices[1];
        assert_eq!(
            (
                digest.task_id,
                digest.task_title.as_deref(),
                digest.posted_by_name.as_deref()
            ),
            (
                Some(task.id),
                Some("Proof the German strings"),
                Some("Petal")
            )
        );
        assert_eq!(
            store.mark_notice_read(first, 1_010).unwrap(),
            NoticeRead::Marked
        );
        assert_eq!(
            store.mark_notice_read(first, 1_020).unwrap(),
            NoticeRead::AlreadyRead
        );
        assert_eq!(
            store.mark_notice_read(NoticeId::new(), 1_020).unwrap(),
            NoticeRead::Missing
        );
        let list = store.notices(1_030, 100).unwrap();
        assert_eq!(list.unread_count, 1);
        assert_eq!(list.notices[1].read_at, Some(1_010), "kept as first marked");
        assert_eq!(
            store.mark_notice_read(second, 900).unwrap(),
            NoticeRead::Marked
        );
        assert_eq!(
            store.notices(1_030, 100).unwrap().notices[0].read_at,
            Some(1_001),
            "a clock that stepped back is not read before the post"
        );
    }

    #[test]
    fn refused_text_stores_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let worker = poster(&store);
        assert_eq!(
            store.post_notice(worker, "", "b", None, 1).unwrap(),
            Err(NoticeRefusal::EmptyTitle)
        );
        assert_eq!(
            store
                .post_notice(worker, "t", &"b".repeat(NOTICE_BODY_MAX_BYTES + 1), None, 1)
                .unwrap(),
            Err(NoticeRefusal::BodyTooLong)
        );
        assert_eq!(store.notices(2, 100).unwrap().retained_count, 0);
    }

    #[test]
    fn notices_are_bounded_by_age_count_and_read_size() {
        let store = TaskStore::in_memory().unwrap();
        let worker = poster(&store);
        for at in 0..=i64::from(MAX_RETAINED) {
            store
                .post_notice(worker, "t", "b", None, 10_000 + at)
                .unwrap()
                .unwrap();
        }
        let list = store.notices(20_000, u32::MAX).unwrap();
        assert_eq!(list.retained_count, MAX_RETAINED, "the oldest went");
        assert_eq!(list.notices.len(), MAX_READ as usize);
        assert_eq!(
            list.notices.last().unwrap().posted_at,
            10_000 + i64::from(MAX_RETAINED) - 199
        );
        let newest = 10_000 + i64::from(MAX_RETAINED);
        assert_eq!(
            store
                .notices(newest + RETENTION_SECONDS, 1)
                .unwrap()
                .retained_count,
            1
        );
        assert_eq!(
            store
                .notices(newest + RETENTION_SECONDS + 1, 1)
                .unwrap()
                .retained_count,
            0
        );
        assert!(store.notices(-1, 1).is_err());
    }
}
