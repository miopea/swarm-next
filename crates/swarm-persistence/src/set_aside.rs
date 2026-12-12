//! Active work its worker set aside for something that goes first (ADR 0270).
//!
//! The move back to Ready carries everything: it stays with its worker, keeps
//! its age and its placing, is briefed again by the ordinary pass, and its note
//! is why. So nothing is stored here. This only reads that move.

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::TaskId;

use crate::shared_tasks::parse_task_id;
use crate::{TaskStore, TaskStoreError};

/// Why the task aliased `$task` is Ready after it started, as JSON, or NULL.
/// It reads the latest move only, so it ends with the next one. A ticket Jira
/// moved back to its queue was not set aside by anybody here.
macro_rules! set_aside_json {
    ($task:literal) => {
        concat!(
            "CASE WHEN ",
            $task,
            ".state = 'ready' THEN
                (SELECT json_object('why', COALESCE(aside.note, ''), 'at', aside.occurred_at)
                 FROM task_activity aside
                 WHERE aside.sequence = (SELECT max(entry.sequence) FROM task_activity entry
                         WHERE entry.task_id = ",
            $task,
            ".id AND entry.kind = 'state_changed')
                   AND aside.from_state = 'active' AND aside.to_state = 'ready'
                   AND aside.actor_kind <> 'jira') END"
        )
    };
}
pub(crate) use set_aside_json;

pub(crate) fn set_aside_from(
    json: &str,
    column: usize,
) -> rusqlite::Result<swarm_domain::TaskSetAside> {
    serde_json::from_str(json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

/// Why this task was set aside, while it is.
pub(crate) fn set_aside(
    transaction: &Transaction<'_>,
    task_id: TaskId,
) -> Result<Option<swarm_domain::TaskSetAside>, TaskStoreError> {
    let json: Option<String> = transaction
        .query_row(
            concat!(
                "SELECT ",
                set_aside_json!("t"),
                " FROM tasks t WHERE t.id = ?1"
            ),
            [task_id.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(json.map(|json| set_aside_from(&json, 0)).transpose()?)
}

/// When a task that was set aside is handed to its worker again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ComesBack {
    /// Nothing else its worker holds is placed before it.
    Next,
    /// Other work its worker holds is placed before it, the first of it here.
    After { task_id: TaskId, title: String },
    /// Something still open keeps it from being handed out.
    Held,
}

impl TaskStore {
    /// When the Ready task `task_id` is handed to its worker, as the ranking
    /// stands now. Shared work its worker may be handed first is not read.
    ///
    /// # Errors
    /// Returns an error when the ranking cannot be read.
    pub fn when_it_comes_back(
        &self,
        task_id: TaskId,
        now: i64,
    ) -> Result<ComesBack, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        crate::ready_order::refresh(&transaction, now)?;
        let place: Option<i64> = transaction
            .query_row(
                "SELECT place FROM ready_places WHERE task_id = ?1",
                [task_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(place) = place else {
            transaction.commit()?;
            return Ok(ComesBack::Held);
        };
        let before: Option<(String, String)> = transaction
            .query_row(
                "SELECT other.id, other.title
                 FROM ready_places ranked JOIN tasks other ON other.id = ranked.task_id
                 WHERE ranked.place < ?2 AND other.assigned_worker_id =
                       (SELECT assigned_worker_id FROM tasks WHERE id = ?1)
                 ORDER BY ranked.place LIMIT 1",
                params![task_id.to_string(), place],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        transaction.commit()?;
        Ok(match before {
            None => ComesBack::Next,
            Some((id, title)) => ComesBack::After {
                task_id: parse_task_id(&id)?,
                title,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use swarm_domain::{
        ProviderKind, ReadyPlacedBy, Task, TaskActivityActor, TaskState, WorkerSessionId,
    };

    use super::*;
    use crate::TaskDispatch;

    const DAY: i64 = 24 * 60 * 60;

    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    /// A store with one running worker, and what files Ready work for it.
    fn worker() -> (TaskStore, WorkerSessionId) {
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/projects/queen").unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/projects/petal",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        (store, session)
    }

    fn ready(store: &TaskStore, session: WorkerSessionId, title: &str, priority: &str) -> TaskId {
        let task = store.create_task(title, "/projects/petal").unwrap().id;
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET priority = ?2 WHERE id = ?1",
                params![task.to_string(), priority],
            )
            .unwrap();
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task(task, session).unwrap();
        task
    }

    fn go(store: &TaskStore, session: WorkerSessionId, task: TaskId, to: TaskState, note: &str) {
        store
            .transition_worker_task(task, to, note, session)
            .unwrap();
    }

    /// What the next delivery pass types into the resting worker's terminal.
    fn briefed(store: &TaskStore) -> Vec<TaskDispatch> {
        store
            .claim_task_dispatches(now(store), &HashSet::new())
            .unwrap()
    }

    fn on_the_board(store: &TaskStore, id: TaskId) -> Task {
        store
            .list_board_tasks()
            .unwrap()
            .into_iter()
            .find(|task| task.id == id)
            .unwrap()
    }

    /// The whole of it: the worker does the other task, and the one it set
    /// aside is briefed to it again without anybody moving it.
    #[test]
    fn work_set_aside_is_briefed_again_once_the_other_task_is_done() {
        let (store, session) = worker();
        let started = ready(&store, session, "Build the export", "normal");
        for brief in briefed(&store) {
            store
                .complete_task_dispatch(&brief.assignment_id, brief.generation, now(&store))
                .unwrap();
        }
        go(&store, session, started, TaskState::Active, "Starting");
        let urgent = ready(&store, session, "Run the granted command", "urgent");

        let why = "The granted command goes first. The branch is pushed.";
        go(&store, session, started, TaskState::Ready, why);
        let aside = on_the_board(&store, started);
        assert_eq!(aside.state, TaskState::Ready);
        assert_eq!(aside.assigned_session_id, Some(session), "it stays theirs");
        assert_eq!(aside.set_aside.unwrap().why, why, "the board says why");

        go(&store, session, urgent, TaskState::Active, "Running it");
        assert!(briefed(&store).is_empty(), "not while the other is Active");

        go(&store, session, urgent, TaskState::Review, "Ran, exit 0");
        let again = briefed(&store);
        assert_eq!(again.len(), 1, "{again:?}");
        assert_eq!(again[0].task_id, started);
        assert_eq!(again[0].set_aside.as_deref(), Some(why));

        go(&store, session, started, TaskState::Active, "Going on");
        assert_eq!(on_the_board(&store, started).set_aside, None);
    }

    /// A reload or a merge is not a task, so nothing else may be waiting. The
    /// worker is told that the same task is what comes next.
    #[test]
    fn with_nothing_placed_before_it_the_same_task_is_next() {
        let (store, session) = worker();
        let started = ready(&store, session, "Build the export", "normal");
        go(&store, session, started, TaskState::Active, "Starting");
        go(
            &store,
            session,
            started,
            TaskState::Ready,
            "A reload first.",
        );
        let next = |store: &TaskStore| store.when_it_comes_back(started, now(store)).unwrap();
        assert_eq!(next(&store), ComesBack::Next);

        ready(&store, session, "Tidy the labels", "low");
        assert_eq!(next(&store), ComesBack::Next, "low work goes after it");
        let urgent = ready(&store, session, "Payments fail", "urgent");
        assert_eq!(
            next(&store),
            ComesBack::After {
                task_id: urgent,
                title: "Payments fail".into()
            }
        );

        go(&store, session, urgent, TaskState::Active, "On it");
        assert_eq!(next(&store), ComesBack::Next);
        go(&store, session, urgent, TaskState::Review, "Fixed");
        assert_eq!(briefed(&store)[0].task_id, started);
    }

    /// Nothing is briefed while the operator is asked about it, so the answer
    /// does not promise that it comes back.
    #[test]
    fn work_with_an_open_decision_does_not_come_back_until_the_answer() {
        let (store, session) = worker();
        let started = ready(&store, session, "Build the export", "normal");
        go(&store, session, started, TaskState::Active, "Starting");
        let queen = store.ensure_queen("/projects/queen").unwrap();
        let hive = store.get_task(started).unwrap().hive_id;
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO decision_requests(id, hive_id, requesting_worker_id, task_id, kind,
                     urgency, title, reason, risk, evidence, suggested_action, allowed_actions)
                 VALUES (?1, ?2, ?3, ?4, 'input', 'normal', 'Which column', 'Two exist',
                     '', '', '', '[]')",
                params![
                    swarm_domain::DecisionRequestId::new().to_string(),
                    hive.to_string(),
                    queen.id.to_string(),
                    started.to_string()
                ],
            )
            .unwrap();
        go(
            &store,
            session,
            started,
            TaskState::Ready,
            "A reload first.",
        );
        assert!(briefed(&store).is_empty());
        assert_eq!(
            store.when_it_comes_back(started, now(&store)).unwrap(),
            ComesBack::Held
        );
    }

    /// It was handed out ahead of other work. If making way for five minutes
    /// cost it that place, half-built work would wait behind work nobody began.
    #[test]
    fn it_keeps_the_age_and_the_placing_it_was_handed_out_with() {
        let (store, session) = worker();
        let old = ready(&store, session, "Ready since Monday", "normal");
        let placed = ready(&store, session, "Placed by hand", "low");
        let newer = ready(&store, session, "Ready since yesterday", "normal");
        let at = now(&store);
        for (task, days) in [(old, 5), (newer, 1)] {
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE task_activity SET occurred_at = ?2
                     WHERE task_id = ?1 AND to_state = 'ready'",
                    params![task.to_string(), at - days * DAY],
                )
                .unwrap();
        }
        let operator = TaskActivityActor::operator();
        store
            .place_task_first(
                placed,
                ReadyPlacedBy::Operator,
                &operator,
                "For the call",
                at,
            )
            .unwrap();
        let order = || {
            crate::ready_order::rank_now(&store, now(&store));
            store
                .list_board_tasks()
                .unwrap()
                .into_iter()
                .filter(|task| task.state == TaskState::Ready)
                .map(|task| task.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(), [placed, old, newer]);

        for task in [old, placed] {
            go(&store, session, task, TaskState::Active, "Starting");
            go(&store, session, task, TaskState::Ready, "A reload first.");
            assert_eq!(order(), [placed, old, newer]);
        }

        // Work that stopped on a wait starts over, as it always has.
        go(&store, session, placed, TaskState::Active, "Starting");
        store.transition_task(placed, TaskState::Blocked).unwrap();
        store.transition_task(placed, TaskState::Ready).unwrap();
        assert_eq!(order(), [old, newer, placed]);
    }
}
