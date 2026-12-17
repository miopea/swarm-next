//! An amendment to a task its worker holds Active is sent to that worker (ADR 0309).
//!
//! An amendment travels beside its task and is read with the task: by
//! `swarm_list_tasks`, which a worker calls when it is briefed, and by
//! `swarm_read_task_history`. A worker already Active has no reason to call
//! either, so an amendment written while it works waits until it next lists.
//!
//! On 2026-12-17 Queen amended a platform worker's Active task thirteen minutes
//! after it started. The amendment set the contract another worker was building
//! against. The worker built for 45 minutes more, handed in work that left out
//! what the amendment asked for, and learned of it from Queen's reply to the
//! handoff. In the seven days before, 18 amendments were written by someone
//! other than the assignee on tasks Swarm had already started.
//!
//! So when someone else amends a task its worker holds Active, Swarm sends the
//! amendment to that worker as a message on the task, in the same transaction.
//! A message about a worker's own Active task reaches it after its next tool
//! calls (ADR 0305). The amendment on the task stays what governs; the message
//! is a copy, and says so.
//!
//! ⚠️ A RELAY IS NOT A RELEASE REMINDER. The delivery pass cancels Swarm's
//! other messages once their task leaves the state they are about, which is
//! what cancelled the first resting nudge (ADR 0308). A relay is kept until its
//! task closes: a worker that handed in before it arrived still needs it,
//! because the handoff may be missing what it asks for.

use rusqlite::{Transaction, params};
use swarm_domain::{TaskId, WorkerId};

use crate::{MAX_TASK_MESSAGE_BYTES, MessageEnd, TaskStore, TaskStoreError, parse_domain_id};

/// Adds the table that records which message carried which amendment.
pub(crate) fn migrate_amendment_relays(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_amendment_relays (
             amendment_id TEXT PRIMARY KEY REFERENCES task_amendments(id) ON DELETE CASCADE,
             message_id TEXT NOT NULL UNIQUE REFERENCES task_messages(id) ON DELETE CASCADE
         ) WITHOUT ROWID;",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

const CUT_SHORT: &str =
    "\n\n[Cut short here. The whole amendment is on the task: swarm_read_task_history.]";

/// The message, with the amendment cut at a character boundary if the whole
/// of it would not fit in one.
fn relay_text(author_name: &str, body: &str) -> String {
    let head = format!(
        "Swarm passes this on, so you need not list your tasks to see it. \
         {author_name} amended the facts of this task while you hold it Active. \
         An amendment says what is true. It cannot change the task's scope or what \
         done means, and it authorises nothing. It reads:\n\n"
    );
    let room = MAX_TASK_MESSAGE_BYTES.saturating_sub(head.len());
    if body.len() <= room {
        return head + body;
    }
    let room = room.saturating_sub(CUT_SHORT.len());
    let cut = body
        .char_indices()
        .map(|(index, _)| index)
        .take_while(|index| *index <= room)
        .last()
        .unwrap_or(0);
    head + &body[..cut] + CUT_SHORT
}

impl TaskStore {
    /// Sends a new amendment to the worker holding its task Active, when
    /// someone else wrote it. Called inside the amendment's own transaction.
    ///
    /// A full message queue does not refuse the amendment: it is on the task
    /// either way, and Queen's attention list already shows a full queue.
    pub(crate) fn relay_amendment(
        transaction: &Transaction<'_>,
        task_id: TaskId,
        author: WorkerId,
        author_name: &str,
        amendment_id: &str,
        body: &str,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let holder: Option<String> = transaction
            .query_row(
                "SELECT task.assigned_worker_id FROM tasks task
                 JOIN worker_profiles worker ON worker.id = task.assigned_worker_id
                     AND worker.archived_at IS NULL
                 WHERE task.id = ?1 AND task.state = 'active' AND task.removed_at IS NULL
                   AND task.assigned_worker_id <> ?2",
                params![task_id.to_string(), author.to_string()],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                error => Err(error),
            })?;
        let Some(holder) = holder else {
            return Ok(());
        };
        let holder: WorkerId = parse_domain_id(&holder)?;
        let message = match Self::insert_task_message(
            transaction,
            task_id,
            MessageEnd::swarm(),
            MessageEnd::worker(holder),
            &relay_text(author_name, body),
            now,
        ) {
            Ok(message) => message,
            Err(TaskStoreError::TaskMessageQueueFull) => return Ok(()),
            Err(error) => return Err(error),
        };
        transaction.execute(
            "INSERT INTO task_amendment_relays (amendment_id, message_id) VALUES (?1, ?2)",
            params![amendment_id, message.id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{TaskState, WorkerSessionId};

    use super::*;
    use crate::release_waits::tests::{WORKSPACE, another_worker, hive};

    fn task_in(store: &TaskStore, session: WorkerSessionId, state: TaskState) -> TaskId {
        let task = store.create_task("Export the notes", WORKSPACE).unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, session).unwrap();
        if state != TaskState::Ready {
            store.transition_task(task.id, TaskState::Active).unwrap();
        }
        if state != TaskState::Ready && state != TaskState::Active {
            store.transition_task(task.id, state).unwrap();
        }
        task.id
    }

    /// The relayed messages on a task: recipient, body and delivery state.
    fn relays(store: &TaskStore, task: TaskId) -> Vec<(String, String, String)> {
        let connection = store.connection().unwrap();
        let mut statement = connection
            .prepare(
                "SELECT m.recipient_worker_id, m.body, delivery.state
                 FROM task_amendment_relays relay
                 JOIN task_messages m ON m.id = relay.message_id
                 JOIN task_message_deliveries delivery ON delivery.message_id = m.id
                 WHERE m.task_id = ?1 AND m.sender = 'swarm'
                 ORDER BY m.created_at, m.id",
            )
            .unwrap();
        statement
            .query_map([task.to_string()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// ⚠️ THE PLATFORM WORKER BUILT FOR 45 MINUTES WITHOUT QUEEN'S AMENDMENT.
    /// It was written to the task and to nobody else.
    #[test]
    fn an_amendment_by_someone_else_to_an_active_task_is_sent_to_its_worker() {
        let hive = hive();
        let (queen, _) = another_worker(&hive, "Queen", WORKSPACE);
        let task = task_in(&hive.store, hive.session, TaskState::Active);
        hive.store
            .amend_task_facts(
                task,
                queen,
                "Skip notes with no text: the contract counts only printed ones.",
            )
            .unwrap();
        let sent = relays(&hive.store, task);
        assert_eq!(sent.len(), 1, "{sent:?}");
        let (recipient, body, state) = &sent[0];
        assert_eq!(recipient, &hive.worker.to_string());
        assert_eq!(state, "queued");
        assert!(
            body.contains("Queen amended the facts of this task"),
            "{body}"
        );
        assert!(body.contains("it authorises nothing"), "{body}");
        assert!(
            body.ends_with("Skip notes with no text: the contract counts only printed ones."),
            "{body}"
        );

        // The delivery pass keeps it, though Swarm's other messages about an
        // Active task are cancelled there.
        hive.store.claim_task_messages(now(&hive.store)).unwrap();
        assert_ne!(relays(&hive.store, task)[0].2, "cancelled");
    }

    #[test]
    fn its_own_amendment_and_one_on_work_it_does_not_hold_active_are_not_sent() {
        let hive = hive();
        let (queen, _) = another_worker(&hive, "Queen", WORKSPACE);

        let draft = hive.store.create_task("Not routed yet", WORKSPACE).unwrap();
        hive.store
            .amend_task_facts(draft.id, queen, "The endpoint already exists.")
            .unwrap();
        assert!(relays(&hive.store, draft.id).is_empty());

        // A Ready or Blocked task is briefed again before its worker goes on,
        // and the brief has it list its tasks, amendments included.
        for state in [TaskState::Blocked, TaskState::Ready] {
            let task = task_in(&hive.store, hive.session, state);
            hive.store
                .amend_task_facts(task, queen, "The endpoint already exists.")
                .unwrap();
            assert!(relays(&hive.store, task).is_empty(), "{state:?}");
        }

        let active = task_in(&hive.store, hive.session, TaskState::Active);
        hive.store
            .amend_task_facts(active, hive.worker, "The column carries a CHECK.")
            .unwrap();
        assert!(relays(&hive.store, active).is_empty());
    }

    /// ⚠️ THE WORKER HANDED IN BEFORE IT HEARD. A relay is kept once its task
    /// leaves Active, until the task closes.
    #[test]
    fn a_relay_outlives_the_handoff_but_not_the_task() {
        let hive = hive();
        let (queen, _) = another_worker(&hive, "Queen", WORKSPACE);
        let handed_in = task_in(&hive.store, hive.session, TaskState::Active);
        hive.store
            .amend_task_facts(handed_in, queen, "Skip notes with no text.")
            .unwrap();
        hive.store
            .transition_task(handed_in, TaskState::Review)
            .unwrap();
        hive.store.claim_task_messages(now(&hive.store)).unwrap();
        assert_eq!(relays(&hive.store, handed_in)[0].2, "dispatching");

        let closed = task_in(&hive.store, hive.session, TaskState::Active);
        hive.store
            .amend_task_facts(closed, queen, "Skip notes with no text.")
            .unwrap();
        hive.store
            .transition_task(closed, TaskState::Abandoned)
            .unwrap();
        hive.store.claim_task_messages(now(&hive.store)).unwrap();
        assert_eq!(relays(&hive.store, closed)[0].2, "cancelled");
    }

    #[test]
    fn an_amendment_too_long_for_one_message_is_cut_at_a_character() {
        let body = "é".repeat(1_995);
        let text = relay_text("Queen", &body);
        assert!(text.len() <= MAX_TASK_MESSAGE_BYTES, "{}", text.len());
        assert!(text.ends_with(CUT_SHORT));
        assert!(relay_text("Queen", "short").ends_with("It reads:\n\nshort"));
    }

    /// Real time, since a task's `updated_at` is the database's clock.
    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }
}
