//! Broken work is undone first, and the operator hears of it (ADR 0259).
//!
//! Queen asks for an undo on a line of its own in her message to the worker
//! that ran the change, and the worker reports on a line of its own. Swarm
//! keeps both, posts the operator a notice when the report arrives, and lists
//! it in Queen's daily summary (ADR 0256).
//!
//! Lines and not tools, because a running session keeps the tools it connected
//! with, and the moment something breaks is the wrong one to find that out.

use rusqlite::{Transaction, params};
use swarm_domain::{NOTICE_TITLE_MAX_CHARS, TaskId, WorkerId};

use crate::{TaskStoreError, queen_sources::value};

/// "Undo now" and not "Undo": her messages and the workers' already use an
/// "Undo:" line to say how a change could be put back.
const UNDO: &str = "undo now:";
const UNDONE: &str = "undone:";
const NOT_UNDONE: &str = "not undone:";

/// What a worker that is asked for an undo is told, since nothing else in its
/// session says how to answer.
const HOW_TO_REPORT: &str = "SWARM: undo this before anything else (ADR 0259). Use only the undo \
    the change itself saved: the swap back, or the values and rows its script wrote down. Then \
    answer Queen on this task with one line of its own: \"Undone: <what was put back, and what \
    shows it>\", or \"Not undone: <why>\". The operator is told what you write.";

pub(crate) fn migrate_queen_undos(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS queen_undos (
             id INTEGER PRIMARY KEY,
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             worker_id TEXT NOT NULL REFERENCES worker_profiles(id),
             broke TEXT,
             asked_at INTEGER,
             undone INTEGER CHECK (undone IN (0, 1)),
             report TEXT,
             reported_at INTEGER,
             CHECK ((asked_at IS NULL) = (broke IS NULL)),
             CHECK ((undone IS NULL) = (report IS NULL)
                AND (undone IS NULL) = (reported_at IS NULL)),
             CHECK (asked_at IS NOT NULL OR reported_at IS NOT NULL)
         );
         CREATE INDEX IF NOT EXISTS queen_undos_by_task ON queen_undos(task_id, reported_at);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

fn line<'body>(body: &'body str, label: &str) -> Option<&'body str> {
    body.lines().find_map(|line| value(line.trim(), label))
}

/// What Queen's message asks to have undone, if it asks.
///
/// # Errors
/// Refuses a line that says nothing.
pub(crate) fn asked(body: &str) -> Result<Option<&str>, TaskStoreError> {
    match line(body, UNDO) {
        Some("") => Err(TaskStoreError::QueenSource(
            "An \"Undo now:\" line says what broke and which undo its change saved, such as the swap \
             back (ADR 0259)"
                .to_owned(),
        )),
        found => Ok(found),
    }
}

/// Queen's message with what its worker must know to answer an undo.
pub(crate) fn with_report_line(body: &str) -> String {
    format!("{}\n\n{HOW_TO_REPORT}", body.trim_end())
}

/// Records that Queen asked `worker` to undo what broke on `task`.
pub(crate) fn record_ask(
    transaction: &Transaction<'_>,
    task: TaskId,
    worker: WorkerId,
    broke: &str,
    now: i64,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "INSERT INTO queen_undos (task_id, worker_id, broke, asked_at) VALUES (?1, ?2, ?3, ?4)",
        params![task.to_string(), worker.to_string(), broke, now],
    )?;
    Ok(())
}

/// Records what a worker's message says of an undo on its task, and tells the
/// operator. A worker that swapped a bad release back before anyone asked
/// reports the same way.
///
/// # Errors
/// Refuses a line that says nothing, and persistence failures.
pub(crate) fn record_report(
    transaction: &Transaction<'_>,
    task: TaskId,
    worker: WorkerId,
    body: &str,
    now: i64,
) -> Result<(), TaskStoreError> {
    let (undone, report) = match (line(body, NOT_UNDONE), line(body, UNDONE)) {
        (Some(why), _) => (false, why),
        (None, Some(what)) => (true, what),
        (None, None) => return Ok(()),
    };
    if report.is_empty() {
        return Err(TaskStoreError::QueenSource(
            "An \"Undone:\" line says what was put back and what shows it, and a \"Not undone:\" \
             line says why (ADR 0259)"
                .to_owned(),
        ));
    }
    let open: Option<(i64, String)> = transaction
        .prepare(
            "SELECT id, broke FROM queen_undos
             WHERE task_id = ?1 AND reported_at IS NULL ORDER BY id DESC LIMIT 1",
        )?
        .query_map([task.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))?
        .next()
        .transpose()?;
    if open.is_some() {
        // Every ask still open on the task is about the same breakage.
        transaction.execute(
            "UPDATE queen_undos SET undone = ?2, report = ?3, reported_at = ?4
             WHERE task_id = ?1 AND reported_at IS NULL",
            params![task.to_string(), undone, report, now],
        )?;
    } else {
        transaction.execute(
            "INSERT INTO queen_undos (task_id, worker_id, undone, report, reported_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![task.to_string(), worker.to_string(), undone, report, now],
        )?;
    }
    let title: String = transaction.query_row(
        "SELECT title FROM tasks WHERE id = ?1",
        [task.to_string()],
        |row| row.get(0),
    )?;
    let head: String = format!("{}: {title}", if undone { "Undone" } else { "Not undone" })
        .chars()
        .take(NOTICE_TITLE_MAX_CHARS)
        .collect();
    let broke = open.map_or_else(
        || "The worker undid this itself, before Queen asked.".to_owned(),
        |(_, broke)| format!("What broke, in Queen's words: {broke}"),
    );
    let after = if undone {
        "What was put back, in the worker's words"
    } else {
        "Why it was not undone, in the worker's words"
    };
    crate::notices::insert(
        transaction,
        &worker.to_string(),
        &head,
        &format!("{broke}\n\n{after}: {report}"),
        Some(task),
        now,
    )?;
    Ok(())
}

/// The undos for Queen's daily summary: each reported in the window, and each
/// still waiting for its report while its task is open.
pub(crate) fn summary_lines(
    transaction: &Transaction<'_>,
    from: i64,
    to: i64,
) -> Result<Vec<String>, TaskStoreError> {
    Ok(transaction
        .prepare(
            "SELECT task.title, undo.undone, COALESCE(undo.report, undo.broke)
             FROM queen_undos undo JOIN tasks task ON task.id = undo.task_id
             WHERE (undo.reported_at >= ?1 AND undo.reported_at < ?2)
                OR (undo.reported_at IS NULL AND undo.asked_at < ?2 AND task.removed_at IS NULL
                    AND task.state NOT IN ('completed', 'abandoned'))
             ORDER BY COALESCE(undo.reported_at, undo.asked_at), undo.id",
        )?
        .query_map(params![from, to], |row| {
            let (title, undone, said): (String, Option<bool>, String) =
                (row.get(0)?, row.get(1)?, row.get(2)?);
            let said: String = said.chars().take(300).collect();
            Ok(match undone {
                Some(true) => format!("- \"{title}\" was undone: {said}"),
                Some(false) => format!("- \"{title}\" could not be undone: {said}"),
                None => format!("- \"{title}\": asked for, and no report yet. {said}"),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?)
}

#[cfg(test)]
mod tests {
    use swarm_domain::{ProviderKind, TaskId, TaskState, WorkerId, WorkerMessagePurpose};

    use crate::{TaskStore, TaskStoreError};

    struct Hive {
        store: TaskStore,
        worker: WorkerId,
        task: TaskId,
    }

    fn hive() -> Hive {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/workspace/queen").unwrap();
        let worker = store
            .create_worker(
                "Shop",
                ProviderKind::ClaudeCode,
                "/workspace/shop",
                false,
                1,
            )
            .unwrap()
            .id;
        store
            .bind_worker_session(worker, swarm_domain::WorkerSessionId::new())
            .unwrap();
        let task = store
            .create_task("Ship the sale page", "/workspace/shop")
            .unwrap()
            .id;
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task, worker).unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        Hive {
            store,
            worker,
            task,
        }
    }

    fn ask(hive: &Hive, body: &str) -> Result<String, TaskStoreError> {
        hive.store
            .send_queen_worker_message(
                hive.task,
                hive.worker,
                WorkerMessagePurpose::AssignedTask,
                body,
                None,
                1_000,
            )
            .map(|message| message.body)
    }

    fn answer(hive: &Hive, body: &str) -> Result<(), TaskStoreError> {
        hive.store
            .message_queen_from_worker(hive.task, hive.worker, body, None, 1_100)
            .map(|_| ())
    }

    fn notices(hive: &Hive) -> Vec<(String, String)> {
        hive.store
            .notices(1_200, 10)
            .unwrap()
            .notices
            .into_iter()
            .map(|notice| (notice.title, notice.body))
            .collect()
    }

    fn summary(hive: &Hive, from: i64, to: i64) -> Vec<String> {
        let mut connection = hive.store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        super::summary_lines(&transaction, from, to).unwrap()
    }

    const ASK: &str = "Checkout fails on the new build.\nUndo now: checkout answers 500 since the \
                       swap; swap back to the last slot.";

    #[test]
    fn an_undo_is_asked_reported_and_told_to_the_operator() {
        let hive = hive();
        let sent = ask(&hive, ASK).unwrap();
        assert!(sent.starts_with("Checkout fails"), "{sent}");
        assert!(
            sent.contains("\"Undone: <what was put back"),
            "the worker is told how to report: {sent}"
        );
        assert!(notices(&hive).is_empty(), "nothing is undone yet");
        assert_eq!(
            summary(&hive, 900, 1_050),
            [
                "- \"Ship the sale page\": asked for, and no report yet. checkout answers 500 since \
              the swap; swap back to the last slot"
            ]
        );

        answer(
            &hive,
            "Swapped back.\nUndone: the last slot serves again, and checkout answers 200.",
        )
        .unwrap();
        let told = notices(&hive);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].0, "Undone: Ship the sale page");
        assert!(told[0].1.contains("in Queen's words: checkout answers 500"));
        assert!(told[0].1.contains("the last slot serves again"));
        assert_eq!(
            summary(&hive, 1_050, 1_200),
            [
                "- \"Ship the sale page\" was undone: the last slot serves again, and checkout \
              answers 200"
            ]
        );
        assert!(
            summary(&hive, 1_200, 1_300).is_empty(),
            "each is listed on the morning after its report"
        );
    }

    #[test]
    fn an_undo_that_failed_says_so() {
        let hive = hive();
        ask(&hive, ASK).unwrap();
        answer(&hive, "Not undone: the last slot was overwritten.").unwrap();
        assert_eq!(notices(&hive)[0].0, "Not undone: Ship the sale page");
        assert_eq!(
            summary(&hive, 1_050, 1_200),
            ["- \"Ship the sale page\" could not be undone: the last slot was overwritten"]
        );
    }

    #[test]
    fn a_worker_that_swapped_back_unasked_reports_the_same_way() {
        let hive = hive();
        answer(
            &hive,
            "Undone: the live check failed, so the last slot serves again.",
        )
        .unwrap();
        let told = notices(&hive);
        assert_eq!(told[0].0, "Undone: Ship the sale page");
        assert!(told[0].1.contains("before Queen asked"), "{}", told[0].1);
    }

    #[test]
    fn an_empty_line_is_refused_and_other_messages_record_nothing() {
        let hive = hive();
        for refused in [
            ask(&hive, "Undo now:").map(|_| ()),
            answer(&hive, "Undone: "),
        ] {
            assert!(
                matches!(refused, Err(TaskStoreError::QueenSource(_))),
                "{refused:?}"
            );
        }
        let plain = ask(&hive, "Undo: say in the card how it is put back.").unwrap();
        assert_eq!(plain, "Undo: say in the card how it is put back.");
        answer(&hive, "It was never undone: nothing broke.").unwrap();
        assert!(notices(&hive).is_empty());
        assert!(summary(&hive, 0, 2_000).is_empty());
    }
}
