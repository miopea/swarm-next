//! What Queen names as her ground when she decides on her own (ADR 0257).
//!
//! She may abandon or retire a task when another task carries its work, when
//! the operator ruled it out, or when there was no work to do. She says which
//! on a line of its own in the note, and Swarm checks what the line names
//! before anything is written. Work with commits or a deployment is closed
//! only on the operator's ruling.
//!
//! An answer she gives a worker cites a ruling the same way, so a worker is
//! never handed one the operator did not make.
//!
//! A line and not a tool argument, because a running session keeps the tool
//! arguments it connected with and could not supply a new one.

use std::str::FromStr as _;

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use swarm_domain::{DecisionRequestId, TaskActivityActor, TaskId, TaskState};

use crate::TaskStoreError;

const CARRIED_BY: &str = "carried by:";
/// The form a date hold already cites a decision in (ADR 0223).
const RULING: &str = "source: decision ";
/// A message from a worker whose word counts as the operator's (ADR 0274).
const WORD: &str = "source: message ";
const NO_WORK: &str = "no work:";

const HOW: &str = "Add one line of its own to say why: \"Carried by: <full task id>\" for a \
                   duplicate or superseded task, naming the task that carries its work; \
                   \"Source: decision <full id>\" when the operator ruled it out; \"Source: \
                   message <full id>\" when a worker whose word counts as theirs said so (ADR \
                   0274); or \"No work: <what shows it>\" when there is nothing to do. Work that builds \
                   nothing and only waits to see something happen once is a check: name \"Kept as \
                   check on: <full id of the finished task>\" with its Check, Due and Pass when \
                   lines, and abandon it with swarm_transition_task (ADR 0359).";

enum Basis<'note> {
    CarriedBy(&'note str),
    Ruling(&'note str),
    Word(&'note str),
    NoWork(&'note str),
    /// A check kept with a finished task, which `waiting_checks` reads.
    KeptCheck,
}

fn refused(why: impl std::fmt::Display) -> TaskStoreError {
    TaskStoreError::QueenSource(format!("{why} (ADR 0257)"))
}

/// The value of `line` when it starts with `label`, in any case.
pub(crate) fn value<'note>(line: &'note str, label: &str) -> Option<&'note str> {
    let start = line.get(..label.len())?;
    start
        .eq_ignore_ascii_case(label)
        .then(|| line[label.len()..].trim().trim_end_matches('.'))
}

fn read_basis(note: &str) -> Result<Basis<'_>, TaskStoreError> {
    let mut found = note.lines().map(str::trim).filter_map(|line| {
        value(line, CARRIED_BY)
            .map(Basis::CarriedBy)
            .or_else(|| value(line, RULING).map(Basis::Ruling))
            .or_else(|| value(line, WORD).map(Basis::Word))
            .or_else(|| value(line, NO_WORK).map(Basis::NoWork))
            .or_else(|| value(line, swarm_domain::KEPT_CHECK_LABEL).map(|_| Basis::KeptCheck))
    });
    let Some(basis) = found.next() else {
        return Err(refused(format!(
            "Closing work that will not be done says why. {HOW}"
        )));
    };
    if found.next().is_some() {
        return Err(refused(format!(
            "Name one reason for closing this, not several. {HOW}"
        )));
    }
    Ok(basis)
}

fn is_queen(connection: &Connection, actor: &TaskActivityActor) -> rusqlite::Result<bool> {
    let Some(id) = &actor.id else {
        return Ok(false);
    };
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_profiles WHERE id = ?1 AND role = 'queen')",
        [id],
        |row| row.get(0),
    )
}

/// Checks what Queen names when she closes `task` without it being done, in
/// the closing's own transaction and before it writes. Anyone else's closing
/// is untouched: the operator needs no reason, and a worker cannot close.
pub(crate) fn confirm_closing(
    transaction: &Transaction<'_>,
    task: TaskId,
    note: &str,
    actor: &TaskActivityActor,
) -> Result<(), TaskStoreError> {
    if !is_queen(transaction, actor)? {
        return Ok(());
    }
    let basis = read_basis(note)?;
    match basis {
        Basis::Ruling(ruling) => return confirm_ruling(transaction, ruling),
        Basis::Word(message) => return confirm_word(transaction, message),
        Basis::KeptCheck => return Ok(()),
        Basis::CarriedBy(_) | Basis::NoWork(_) => {}
    }
    let shipped: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_commits WHERE task_id = ?1)
             OR EXISTS(SELECT 1 FROM task_deployments WHERE task_id = ?1)",
        [task.to_string()],
        |row| row.get(0),
    )?;
    if shipped {
        return Err(refused(
            "This task has commits or a deployment recorded, so closing it as not done is the \
             operator's. Ask them with one decision, then cite it: \"Source: decision <full \
             id>\". If its work is finished, it completes on its evidence instead.",
        ));
    }
    match basis {
        Basis::CarriedBy(carrier) => confirm_carrier(transaction, task, carrier),
        Basis::NoWork("") => Err(refused(
            "A \"No work:\" line says what shows there is nothing to do, such as what you read \
             or measured.",
        )),
        Basis::NoWork(_) | Basis::Ruling(_) | Basis::Word(_) | Basis::KeptCheck => Ok(()),
    }
}

/// Checks each ruling Queen cites on a line of its own in an answer to a
/// worker. An answer that cites none is hers to send: Swarm cannot tell a
/// product question from any other.
pub(crate) fn confirm_answer(connection: &Connection, body: &str) -> Result<(), TaskStoreError> {
    for ruling in body.lines().filter_map(|line| value(line.trim(), RULING)) {
        confirm_ruling(connection, ruling)?;
    }
    Ok(())
}

fn confirm_ruling(connection: &Connection, ruling: &str) -> Result<(), TaskStoreError> {
    let resolved = match DecisionRequestId::from_str(ruling) {
        Ok(id) => crate::queen_grants::operator_resolved(connection, id)?,
        Err(_) => false,
    };
    if resolved {
        Ok(())
    } else {
        Err(refused(
            "A \"Source: decision\" line holds only the full id of a decision the operator \
             resolved in this Hive and nobody superseded. Their word relayed in a message is \
             not one, nor is a card you granted: ask them with a decision.",
        ))
    }
}

/// A named worker's message closes work as the operator's own word would
/// (ADR 0274). Any other worker's message is a claim.
fn confirm_word(connection: &Connection, message: &str) -> Result<(), TaskStoreError> {
    if crate::worker_word::speaks_for_the_operator(connection, message)? {
        Ok(())
    } else {
        Err(refused(
            "A \"Source: message\" line here holds only the full id of a message Swarm marks \
             operator_word: one sent to you by a worker whose word the operator made count as \
             theirs. Any other worker's message is a claim, so ask the operator with a decision.",
        ))
    }
}

fn confirm_carrier(
    connection: &Connection,
    task: TaskId,
    carrier: &str,
) -> Result<(), TaskStoreError> {
    let Ok(carrier) = TaskId::from_str(carrier) else {
        return Err(refused(
            "A \"Carried by:\" line holds only the full id of the one task that carries this work.",
        ));
    };
    if carrier == task {
        return Err(refused("A task cannot carry its own work."));
    }
    let state: Option<String> = connection
        .query_row(
            "SELECT carrier.state FROM tasks carrier JOIN tasks task ON task.id = ?2
             WHERE carrier.id = ?1 AND carrier.removed_at IS NULL
               AND carrier.hive_id = task.hive_id",
            params![carrier.to_string(), task.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    match state.as_deref().map(TaskState::from_str) {
        None => Err(refused(format!("Task {carrier} is not on this board."))),
        Some(Ok(TaskState::Abandoned)) => Err(refused(format!(
            "Task {carrier} is abandoned, so it carries no work. Name the task that does."
        ))),
        Some(Ok(_)) => Ok(()),
        Some(Err(_)) => Err(TaskStoreError::IntegrityFailure("task state".to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        DecisionRequestKind, DecisionUrgency, ProviderKind, TaskActivityActor, TaskId, TaskState,
        WorkerId,
    };

    use crate::{NewDecisionRequest, TaskStore, TaskStoreError};

    struct Hive {
        store: TaskStore,
        queen: TaskActivityActor,
        worker: WorkerId,
    }

    fn hive() -> Hive {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap().id;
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
        Hive {
            store,
            queen: TaskActivityActor::worker(queen),
            worker,
        }
    }

    fn task(hive: &Hive, title: &str) -> TaskId {
        hive.store.create_task(title, "/workspace/shop").unwrap().id
    }

    /// Queen abandons `task` with `note`: the refusal's words, or nothing.
    fn abandon(hive: &Hive, task: TaskId, note: &str) -> Result<(), String> {
        closed(
            hive.store
                .transition_task_with_note_as(task, TaskState::Abandoned, note, &hive.queen)
                .map(|_| ()),
        )
    }

    fn closed(result: Result<(), TaskStoreError>) -> Result<(), String> {
        result.map_err(|error| match error {
            TaskStoreError::QueenSource(why) => why,
            other => panic!("refused for its closing: {other:?}"),
        })
    }

    fn state(hive: &Hive, task: TaskId) -> TaskState {
        hive.store.get_task(task).unwrap().state
    }

    fn decision(hive: &Hive, answered: bool) -> String {
        let actions = ["Drop it".to_owned()];
        let id = hive
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: hive.worker,
                task_id: None,
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Drop the old banner?",
                summary: "Nobody uses it.",
                reason: "It is the operator's to drop.",
                risk: "",
                evidence: "",
                suggested_action: "Drop it",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap()
            .id;
        if answered {
            hive.store
                .resolve_decision_request(id, "Drop it", "", "inbox")
                .unwrap();
        }
        id.to_string()
    }

    fn record_commit(hive: &Hive, task: TaskId) {
        hive.store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO task_commits (task_id, sha, verdict, subject, changed_paths, recorded_at)
                 VALUES (?1, '0123456789abcdef0123456789abcdef01234567', 'present', 'Work', '[]', 1)",
                [task.to_string()],
            )
            .unwrap();
    }

    #[test]
    fn a_duplicate_names_the_task_that_carries_its_work() {
        let hive = hive();
        let carrier = task(&hive, "Fix the checkout");
        let duplicate = task(&hive, "Checkout is broken");

        let why = abandon(&hive, duplicate, "Same thing as the other one.").unwrap_err();
        assert!(
            why.contains("Carried by:")
                && why.contains("Source: decision")
                && why.contains("No work:"),
            "the refusal says every way to name it: {why}"
        );
        assert_eq!(state(&hive, duplicate), TaskState::Draft, "nothing moved");

        for (line, says) in [
            (
                format!("Carried by: {}", &carrier.to_string()[..13]),
                "full id",
            ),
            (format!("Carried by: {duplicate}"), "its own work"),
            (
                format!("Carried by: {}", TaskId::new()),
                "not on this board",
            ),
            (
                format!("Carried by: {carrier}\nNo work: none"),
                "one reason",
            ),
        ] {
            let why = abandon(&hive, duplicate, &line).unwrap_err();
            assert!(why.contains(says), "{line}: {why}");
        }

        abandon(
            &hive,
            duplicate,
            &format!("The same fault, filed twice.\ncarried by: {carrier}"),
        )
        .unwrap();
        assert_eq!(state(&hive, duplicate), TaskState::Abandoned);

        let third = task(&hive, "Checkout fails");
        let why = abandon(&hive, third, &format!("Carried by: {duplicate}")).unwrap_err();
        assert!(why.contains("carries no work"), "{why}");
    }

    #[test]
    fn work_with_commits_is_closed_only_on_the_operators_ruling() {
        let hive = hive();
        let carrier = task(&hive, "The new banner");
        let built = task(&hive, "The old banner");
        record_commit(&hive, built);

        for line in [
            format!("Carried by: {carrier}"),
            "No work: the new one replaced it".to_owned(),
        ] {
            let why = abandon(&hive, built, &line).unwrap_err();
            assert!(why.contains("the operator's"), "{line}: {why}");
        }
        for unanswered in [decision(&hive, false), carrier.to_string()] {
            let why = abandon(&hive, built, &format!("Source: decision {unanswered}")).unwrap_err();
            assert!(why.contains("the operator resolved"), "{why}");
        }
        assert_eq!(state(&hive, built), TaskState::Draft);

        let ruling = decision(&hive, true);
        abandon(&hive, built, &format!("Source: decision {ruling}")).unwrap();
        assert_eq!(state(&hive, built), TaskState::Abandoned);
    }

    /// A ruling somebody recorded as superseded no longer stands on its own.
    #[test]
    fn a_superseded_ruling_closes_nothing() {
        let hive = hive();
        let dropped = task(&hive, "The old banner");
        let ruling = decision(&hive, true);
        let replacement = decision(&hive, true);
        hive.store
            .supersede_decision_request(
                ruling.parse().unwrap(),
                replacement.parse().unwrap(),
                hive.worker,
                "It was asked about the wrong banner.",
            )
            .unwrap();
        let why = abandon(&hive, dropped, &format!("Source: decision {ruling}")).unwrap_err();
        assert!(why.contains("nobody superseded"), "{why}");
        abandon(&hive, dropped, &format!("Source: decision {replacement}.")).unwrap();
    }

    /// An answer that cites a ruling cites one the operator made. One that
    /// cites none is sent as it is, and so is prose about sources.
    #[test]
    fn an_answer_cites_only_a_ruling_the_operator_made() {
        let hive = hive();
        let asked = task(&hive, "Which banner stays?");
        hive.store.transition_task(asked, TaskState::Ready).unwrap();
        hive.store
            .assign_task_to_worker(asked, hive.worker)
            .unwrap();
        let answer = |body: &str| {
            hive.store.send_queen_worker_message(
                asked,
                hive.worker,
                swarm_domain::WorkerMessagePurpose::AssignedTask,
                body,
                None,
                10,
            )
        };
        let sent = || hive.store.task_messages(asked).unwrap().len();

        let pending = decision(&hive, false);
        let why =
            closed(answer(&format!("Keep the new one.\nSource: decision {pending}")).map(|_| ()))
                .unwrap_err();
        assert!(why.contains("the operator"), "{why}");
        assert_eq!(sent(), 0, "a refused answer is not recorded");

        let ruling = decision(&hive, true);
        for body in [
            format!("Keep the new one.\nSource: decision {ruling}"),
            "Keep the new one.\nSource: docs/banners.md".to_owned(),
            "Sources disagree, so measure it first.".to_owned(),
        ] {
            answer(&body).unwrap();
        }
        assert_eq!(sent(), 3);
    }

    #[test]
    fn work_that_needs_nothing_done_says_what_shows_it() {
        let hive = hive();
        let reminder = task(&hive, "Re: your ticket");
        let why = abandon(&hive, reminder, "No work:").unwrap_err();
        assert!(why.contains("what you read"), "{why}");
        abandon(
            &hive,
            reminder,
            "No work: the mail is a reminder and asks for nothing.",
        )
        .unwrap();
        assert_eq!(state(&hive, reminder), TaskState::Abandoned);
    }

    #[test]
    fn retiring_work_names_the_same_things() {
        let hive = hive();
        let carrier = task(&hive, "Fix the checkout");
        let duplicate = task(&hive, "Checkout is broken");
        let retire = |note: &str| closed(hive.store.remove_task_as(duplicate, &hive.queen, note));

        let why = retire("A duplicate.").unwrap_err();
        assert!(why.contains("Carried by:"), "{why}");
        assert_eq!(state(&hive, duplicate), TaskState::Draft, "still there");
        retire(&format!("Carried by: {carrier}")).unwrap();
    }

    #[test]
    fn the_operator_closes_work_without_naming_anything() {
        let hive = hive();
        let operator = TaskActivityActor::operator();
        let dropped = task(&hive, "The old banner");
        record_commit(&hive, dropped);
        hive.store
            .transition_task_with_note_as(dropped, TaskState::Abandoned, "", &operator)
            .unwrap();
        let removed = task(&hive, "Another");
        hive.store.remove_task_as(removed, &operator, "").unwrap();
    }
}
