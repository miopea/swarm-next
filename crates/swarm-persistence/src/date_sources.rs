//! Checks a date hold's Source line against the record it cites (ADR 0223).

use rusqlite::{OptionalExtension, Transaction, params};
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

/// Refuses an agent starting Ready work whose own words say it may not start
/// yet (ADR 0286). Ready means it can start now, so work with a later start
/// date is held until then and comes back to its worker by itself. The
/// operator may start it anyway, and Swarm's own moves are not checked.
pub(crate) fn ensure_start_date_reached(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    actor: &TaskActivityActor,
    now: i64,
) -> Result<(), TaskStoreError> {
    if actor.kind != TaskActivityActorKind::Worker {
        return Ok(());
    }
    let Some(named) = start_date(transaction, &task_id.to_string(), actor.id.as_deref())? else {
        return Ok(());
    };
    let Some(day) = chrono::NaiveDate::from_ymd_opt(named.year, named.month, named.day) else {
        return Ok(());
    };
    let starts_at = start_of_day(transaction, day)?;
    // Within the hour it is near enough: a hold must reach at least an hour.
    if starts_at - now < swarm_domain::MIN_WAIT_SECONDS {
        return Ok(());
    }
    let quote = &named.quote;
    let at = swarm_domain::format_rfc3339_seconds(starts_at);
    let until = swarm_domain::format_rfc3339_seconds(
        starts_at.min(now + swarm_domain::MAX_WAIT_SECONDS - 60),
    );
    let later = if until == at {
        String::new()
    } else {
        " A hold reaches at most 30 days, so it is looked at again then.".to_owned()
    };
    Err(TaskStoreError::NotYetStartable(format!(
        "This task's own words say \"{quote}\", so it cannot start before {at}. Ready \
         means work can start now (ADR 0286): block it with this note, and it comes \
         back to its worker by itself.{later}\nBlocked until: {until}\nSource: task text \
         \"{quote}\"\nIf that date no longer holds, Queen amends the task to say \"Do not \
         start before YYYY-MM-DD\" with the right day: the newest amendment that names \
         one decides, and a day that has come lets it start. Your own amendments do not \
         move it. The operator's own start is never held."
    )))
}

/// The start date the task's words name. The newest amendment that names one
/// decides, so a correction moves it either way and a day that has come lifts
/// it. With none, the latest date in its title, description and operator
/// instruction holds. The amendments of `starter`, the worker starting it, are
/// not read: a worker does not move its own start.
fn start_date(
    transaction: &Transaction<'_>,
    task: &str,
    starter: Option<&str>,
) -> Result<Option<swarm_domain::NamedStartDate>, TaskStoreError> {
    let mut amendments = transaction.prepare(
        "SELECT body FROM task_amendments WHERE task_id = ?1 AND author_worker_id IS NOT ?2
         ORDER BY created_at DESC, id DESC LIMIT ?3",
    )?;
    let amended = amendments
        .query_map(params![task, starter, MAX_AMENDMENTS_READ], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .find_map(|body| swarm_domain::named_start_date(body));
    if amended.is_some() {
        return Ok(amended);
    }
    let filed: Option<String> = transaction
        .query_row(
            "SELECT title || char(10) || description || char(10) || operator_instruction
             FROM tasks WHERE id = ?1",
            [task],
            |row| row.get(0),
        )
        .optional()?;
    Ok(filed.as_deref().and_then(swarm_domain::named_start_date))
}

/// When `day` starts for the operator: in their Night Watch time zone, or in
/// UTC while they have not set one.
fn start_of_day(
    transaction: &Transaction<'_>,
    day: chrono::NaiveDate,
) -> Result<i64, TaskStoreError> {
    match crate::night_watch::own_configuration(transaction)? {
        Some(config) => config.start_of_day(day),
        None => Ok(day
            .and_hms_opt(0, 0, 0)
            .map_or(0, |midnight| midnight.and_utc().timestamp())),
    }
}

/// Whether the task's title, description, operator instruction or an
/// amendment says `quote`, folded for spacing, case and quote marks.
fn says(transaction: &Transaction<'_>, task: &str, quote: &str) -> Result<bool, TaskStoreError> {
    let quote = swarm_domain::fold_for_quote(quote);
    Ok(task_texts(transaction, task)?
        .iter()
        .any(|text| swarm_domain::fold_for_quote(text).contains(&quote)))
}

/// The task's own words: its title, description and operator instruction,
/// then its newest amendments.
fn task_texts(transaction: &Transaction<'_>, task: &str) -> Result<Vec<String>, TaskStoreError> {
    let mut statement = transaction.prepare(
        "SELECT title || char(10) || description || char(10) || operator_instruction
         FROM tasks WHERE id = ?1
         UNION ALL
         SELECT body FROM (SELECT body FROM task_amendments WHERE task_id = ?1
                           ORDER BY created_at DESC LIMIT ?2)",
    )?;
    Ok(statement
        .query_map(params![task, MAX_AMENDMENTS_READ], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        DecisionRequestKind, DecisionUrgency, ProviderKind, TaskActivityActor, TaskId, TaskState,
        WorkerId, WorkerSessionId,
    };

    use crate::{NewDecisionRequest, TaskStore, TaskStoreError};

    /// A worker with a Ready task of its own, not yet started, whose words
    /// are `description` with `{day}` read as the date `offset` from today.
    fn dated(store: &TaskStore, description: &str, offset: &str) -> (WorkerId, TaskId, String) {
        let day: String = store
            .connection()
            .unwrap()
            .query_row("SELECT date('now', ?1)", [offset], |row| row.get(0))
            .unwrap();
        let worker = store
            .create_worker(
                &format!("Builder {offset}"),
                ProviderKind::ClaudeCode,
                "/workspace",
                false,
                1,
            )
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let task = store
            .create_task("Open the winter sale", "/workspace")
            .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET description = ?2 WHERE id = ?1",
                [task.id.to_string(), description.replace("{day}", &day)],
            )
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        (worker.id, task.id, day)
    }

    /// Ready means work can start now (ADR 0286; the operator, 2026-12-12).
    /// Work whose own words date its start later is not started: the refusal
    /// hands over the hold that fits, and that hold is accepted as written.
    #[test]
    fn ready_work_its_own_words_date_later_is_held_not_started() {
        let store = TaskStore::in_memory().unwrap();
        let zone = crate::NightWatchConfiguration::new(false, "America/New_York", 22 * 60, 7 * 60);
        store.set_night_watch_configuration(&zone.unwrap()).unwrap();
        let (worker, task, day) =
            dated(&store, "Launch it.\nDO NOT START BEFORE {day}.", "+3 days");
        let actor = TaskActivityActor::worker(worker);
        let Err(TaskStoreError::NotYetStartable(said)) =
            store.transition_task_with_note_as(task, TaskState::Active, "", &actor)
        else {
            panic!("a dated start is refused");
        };
        // Midnight where the operator is: five hours after UTC's in December.
        assert!(
            said.contains(&format!("Blocked until: {day}T05:00:00Z")),
            "{said}"
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Ready);
        let note = said
            .lines()
            .skip_while(|line| !line.starts_with("Blocked until:"))
            .take(2)
            .collect::<Vec<_>>()
            .join("\n");
        store
            .transition_task_with_note_as(task, TaskState::Blocked, &note, &actor)
            .unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
    }

    #[test]
    fn a_start_date_that_has_come_or_the_operator_s_own_start_holds_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let (worker, passed, _) = dated(&store, "Do not start before {day}.", "-1 days");
        store
            .transition_task_with_note_as(
                passed,
                TaskState::Active,
                "",
                &TaskActivityActor::worker(worker),
            )
            .unwrap();
        let (_, later, _) = dated(&store, "Do not start before {day}.", "+3 days");
        store
            .transition_task_with_note_as(
                later,
                TaskState::Active,
                "",
                &TaskActivityActor::operator(),
            )
            .unwrap();
    }

    /// The day `offset` from today, as YYYY-MM-DD.
    fn day(store: &TaskStore, offset: &str) -> String {
        store
            .connection()
            .unwrap()
            .query_row("SELECT date('now', ?1)", [offset], |row| row.get(0))
            .unwrap()
    }

    /// Queen's review of ADR 0286: amendments only append, so a correction
    /// has to be able to move a start date either way, and to lift it. The
    /// newest one that names a date decides; the worker's own do not count.
    #[test]
    fn a_newer_correction_moves_or_lifts_a_start_date_but_not_the_worker_s_own() {
        let store = TaskStore::in_memory().unwrap();
        let (worker, task, _) = dated(&store, "Do NOT start before {day}.", "+3 days");
        let queen = store
            .create_worker("Queen", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let start = |actor: &TaskActivityActor| {
            store.transition_task_with_note_as(task, TaskState::Active, "", actor)
        };
        let me = TaskActivityActor::worker(worker);
        let amend = |author: WorkerId, offset: &str| {
            let words = format!("Do not start before {}.", day(&store, offset));
            store.amend_task_facts(task, author, &words).unwrap();
        };

        amend(worker, "-1 days");
        assert!(
            matches!(start(&me), Err(TaskStoreError::NotYetStartable(_))),
            "a worker does not lift its own start"
        );
        amend(queen.id, "+5 days");
        let Err(TaskStoreError::NotYetStartable(said)) = start(&me) else {
            panic!("a later date still holds");
        };
        let later = day(&store, "+5 days");
        assert!(said.contains(&format!("Blocked until: {later}T")), "{said}");
        amend(queen.id, "+2 days");
        let Err(TaskStoreError::NotYetStartable(said)) = start(&me) else {
            panic!("an earlier date still holds");
        };
        let earlier = day(&store, "+2 days");
        assert!(
            said.contains(&format!("Blocked until: {earlier}T")),
            "{said}"
        );
        amend(queen.id, "-1 days");
        start(&me).expect("a day that has come lets it start");
    }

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
