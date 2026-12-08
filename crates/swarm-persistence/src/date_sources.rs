//! Checks a date hold's Source line against the record it cites (ADR 0223).

use rusqlite::{Transaction, params};
use swarm_domain::{DateSource, TaskActivityActor, TaskActivityActorKind, TaskId};

use crate::TaskStoreError;

/// How many amendments a quote is looked for in.
const MAX_AMENDMENTS_READ: i64 = 200;

/// Refuses a worker's date hold unless the record it cites exists and is
/// this task's (ADR 0223).
///
/// Queen and the operator set dates themselves, and Swarm's own moves cite
/// what they act on, so only an ordinary worker's hold is checked. A Check
/// task's hold before its time carries its own source, the Check line
/// (ADR 0222, ADR 0225).
pub(crate) fn ensure_date_source(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    note: &str,
    actor: &TaskActivityActor,
    check_holds: bool,
) -> Result<(), TaskStoreError> {
    if check_holds
        || actor.kind != TaskActivityActorKind::Worker
        || !swarm_domain::names_a_date_hold(note)
    {
        return Ok(());
    }
    let Some(worker) = actor.id.as_deref() else {
        return Ok(());
    };
    let queen: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_profiles WHERE id = ?1 AND role = 'queen')",
        [worker],
        |row| row.get(0),
    )?;
    if queen {
        return Ok(());
    }
    let source = swarm_domain::parse_date_source(note)
        .map_err(|error| TaskStoreError::InvalidTaskWait(error.message()))?;
    let task = task_id.to_string();
    let (found, why) = match &source {
        DateSource::Decision(id) => (
            transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM decision_requests d
                     JOIN task_decision_membership m ON m.decision_id = d.id AND m.task_id = ?2
                     WHERE d.id = ?1 AND d.state = 'resolved'
                       AND d.granted_by_queen IS NULL AND d.superseded_by IS NULL)",
                params![id, task],
                |row| row.get(0),
            )?,
            format!("Decision {id} is not a resolved operator decision on this task."),
        ),
        DateSource::Message(id) => (
            transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM task_messages
                     WHERE id = ?1 AND task_id = ?2 AND sender IN ('queen','operator'))",
                params![id, task],
                |row| row.get(0),
            )?,
            format!("Message {id} is not from Queen or the operator on this task."),
        ),
        DateSource::TaskText(quote) => (
            says(transaction, &task, quote)?,
            format!("This task's own text does not say \"{quote}\"."),
        ),
    };
    if found {
        Ok(())
    } else {
        Err(TaskStoreError::InvalidTaskWait(format!(
            "{why} {}",
            swarm_domain::date_source_advice()
        )))
    }
}

/// Whether the task's title, description, operator instruction or an
/// amendment says `quote`, folded for spacing, case and quote marks.
fn says(transaction: &Transaction<'_>, task: &str, quote: &str) -> Result<bool, TaskStoreError> {
    let texts: Vec<String> = {
        let mut statement = transaction.prepare(
            "SELECT title || char(10) || description || char(10) || operator_instruction
             FROM tasks WHERE id = ?1
             UNION ALL
             SELECT body FROM (SELECT body FROM task_amendments WHERE task_id = ?1
                               ORDER BY created_at DESC LIMIT ?2)",
        )?;
        statement
            .query_map(params![task, MAX_AMENDMENTS_READ], |row| row.get(0))?
            .collect::<Result<_, _>>()?
    };
    let quote = swarm_domain::fold_for_quote(quote);
    Ok(texts
        .iter()
        .any(|text| swarm_domain::fold_for_quote(text).contains(&quote)))
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        DecisionRequestKind, DecisionUrgency, ProviderKind, TaskActivityActor, TaskId, TaskState,
        WorkerId, WorkerSessionId,
    };

    use crate::{NewDecisionRequest, TaskStore, TaskStoreError};

    /// A store with a running worker holding one Active task.
    fn working(description: &str) -> (TaskStore, WorkerId, TaskId) {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Builder", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let task = store
            .create_task("Open the spring sale", "/workspace")
            .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET description = ?2 WHERE id = ?1",
                [task.id.to_string(), description.to_owned()],
            )
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        (store, worker.id, task.id)
    }

    fn hold(store: &TaskStore) -> String {
        let at: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch() + 3 * 86400", [], |row| row.get(0))
            .unwrap();
        format!(
            "Blocked until: {}",
            swarm_domain::format_rfc3339_seconds(at)
        )
    }

    fn block_as(
        store: &TaskStore,
        task: TaskId,
        actor: &TaskActivityActor,
        source: &str,
    ) -> Result<(), TaskStoreError> {
        let note = format!("{}\n{source}", hold(store));
        store
            .transition_task_with_note_as(task, TaskState::Blocked, &note, actor)
            .map(|_| ())
    }

    fn refused_saying(result: Result<(), TaskStoreError>, words: &str) {
        let Err(TaskStoreError::InvalidTaskWait(said)) = result else {
            panic!("refused as a wait: {result:?}");
        };
        assert!(said.contains(words), "{said}");
        assert!(said.contains(swarm_domain::DATE_SOURCE_FORM), "{said}");
    }

    fn message_on(store: &TaskStore, task: TaskId, sender: &str) -> String {
        let id = uuid::Uuid::now_v7().to_string();
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO task_messages (id, task_id, sender, recipient, body)
                 VALUES (?1, ?2, ?3, CASE WHEN ?3 = 'worker' THEN 'queen' ELSE 'worker' END,
                         'Hold it until the sale opens on the 16th.')",
                [id.clone(), task.to_string(), sender.to_owned()],
            )
            .unwrap();
        id
    }

    #[test]
    fn a_worker_s_date_hold_without_a_source_is_refused_and_nothing_moves() {
        let (store, worker, task) = working("Open the sale page.");
        let refused = block_as(&store, task, &TaskActivityActor::worker(worker), "");
        refused_saying(refused, "leave it Ready");
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);

        // The task's own words, a message from Queen or the operator, and the
        // operator's ruling are each a source.
        let (store, worker, task) = working("Launch hold: not before Dec 16, per the vendor.");
        let me = TaskActivityActor::worker(worker);
        refused_saying(
            block_as(&store, task, &me, "Source: task text \"not before Dec 17\""),
            "does not say",
        );
        block_as(
            &store,
            task,
            &me,
            "Source: task text \"NOT before  Dec 16\"",
        )
        .unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
    }

    #[test]
    fn a_message_counts_only_from_queen_or_the_operator_on_this_task() {
        let (store, worker, task) = working("Open the sale page.");
        let me = TaskActivityActor::worker(worker);
        let own = message_on(&store, task, "worker");
        refused_saying(
            block_as(&store, task, &me, &format!("Source: message {own}")),
            "is not from Queen or the operator",
        );
        let elsewhere_task = store.create_task("Elsewhere", "/workspace").unwrap().id;
        let elsewhere = message_on(&store, elsewhere_task, "queen");
        refused_saying(
            block_as(&store, task, &me, &format!("Source: message {elsewhere}")),
            "on this task",
        );
        let queen = message_on(&store, task, "queen");
        block_as(&store, task, &me, &format!("Source: Queen message {queen}")).unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
    }

    #[test]
    fn a_decision_counts_once_the_operator_has_resolved_it_on_this_task() {
        let (store, worker, task) = working("Open the sale page.");
        let decision = store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker,
                task_id: Some(task),
                kind: DecisionRequestKind::Input,
                urgency: DecisionUrgency::Normal,
                title: "When does the sale open?",
                summary: "The vendor has not said.",
                reason: "The page must not go up early",
                risk: "",
                evidence: "",
                suggested_action: "Hold until Dec 16",
                allowed_actions: &["Hold until Dec 16".to_owned()],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        let source = format!("Source: decision {}", decision.id);
        let me = TaskActivityActor::worker(worker);
        if store.get_task(task).unwrap().state != TaskState::Active {
            store.transition_task(task, TaskState::Active).unwrap();
        }
        refused_saying(
            block_as(&store, task, &me, &source),
            "is not a resolved operator decision",
        );
        store
            .resolve_decision_request(decision.id, "Hold until Dec 16", "", "test")
            .unwrap();
        let state = store.get_task(task).unwrap().state;
        if state == TaskState::Blocked {
            store.transition_task(task, TaskState::Ready).unwrap();
        }
        if store.get_task(task).unwrap().state != TaskState::Active {
            store.transition_task(task, TaskState::Active).unwrap();
        }
        block_as(&store, task, &me, &source).unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
    }

    #[test]
    fn queen_the_operator_and_a_recheck_need_no_source() {
        let (store, _, task) = working("Open the sale page.");
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        block_as(&store, task, &TaskActivityActor::worker(queen.id), "").unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);

        let (store, _, task) = working("Open the sale page.");
        block_as(&store, task, &TaskActivityActor::operator(), "").unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);

        // A Recheck on someone off the board is a cadence, not a date hold.
        let (store, worker, task) = working("Open the sale page.");
        let recheck: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch() + 86400", [], |row| row.get(0))
            .unwrap();
        store
            .transition_task_with_note_as(
                task,
                TaskState::Blocked,
                &format!(
                    "Waiting on: The vendor\nNeeds: the sale date\nRecheck: {}",
                    swarm_domain::format_rfc3339_seconds(recheck)
                ),
                &TaskActivityActor::worker(worker),
            )
            .unwrap();
    }
}
