//! A worker the operator chose for a task keeps it (ADR 0333).
//!
//! The operator's pin on the board already outlasted Swarm's own routing
//! (ADR 0200, ADR 0282), but nothing stopped Queen from routing the task again,
//! and a declined pin of hers shared it. Nobody could name the worker before
//! the task first went Ready either, so work the operator meant for one worker
//! was shared, handed out and started elsewhere within seconds.
//!
//! The choice is recorded on the pin itself, `task_routes.operators_choice`,
//! when the operator pins on the board, when a worker whose word counts as the
//! operator's (ADR 0274) names the worker as it files, and when Queen pins on a
//! cited message or decision of theirs. While the latest line routing the task
//! is that choice, only the operator, or their newer word, moves it.

use std::str::FromStr as _;

use rusqlite::{Connection, OptionalExtension as _, Transaction};
use swarm_domain::{
    DecisionRequestId, Task, TaskActivityActor, TaskActivityActorKind, TaskId, WorkerId,
};

use crate::shared_tasks::{TaskRouting, pin_within};
use crate::{TaskStore, TaskStoreError};

/// The most of the operator's words a relayed choice carries.
pub const MAX_CHOSEN_WORDS_CHARS: usize = 300;

/// Whether a pin was the operator's choice. Each pin the operator made on the
/// board before this is one: its routing line is theirs.
pub(crate) fn migrate_operators_choice(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    crate::add_column_once(
        transaction,
        "task_routes",
        "operators_choice",
        "INTEGER NOT NULL DEFAULT 0 CHECK (operators_choice IN (0, 1))",
        version,
    )?;
    transaction.execute(
        "UPDATE task_routes SET operators_choice = 1
         WHERE route = 'pinned' AND operators_choice = 0
           AND activity_sequence IN (SELECT sequence FROM task_activity
                                     WHERE actor_kind = 'operator')",
        [],
    )?;
    Ok(())
}

/// How Swarm knows the operator chose the worker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperatorsWord<'a> {
    /// Their words, relayed by the worker making the move, whose word counts
    /// as theirs (ADR 0274).
    Relayed(&'a str),
    /// A message Swarm marks as carrying their word, by full id.
    Message(&'a str),
    /// A decision they resolved, by full id.
    Decision(&'a str),
}

impl<'a> OperatorsWord<'a> {
    /// Reads `message <full id>` or `decision <full id>`, with or without a
    /// leading `Source:`, as a note cites them (ADR 0257).
    #[must_use]
    pub fn cited(source: &'a str) -> Option<Self> {
        let source = source.trim();
        let source = crate::queen_sources::value(source, "source:").unwrap_or(source);
        crate::queen_sources::value(source, "message ")
            .map(Self::Message)
            .or_else(|| crate::queen_sources::value(source, "decision ").map(Self::Decision))
    }
}

/// A worker the operator chose, given as a task is filed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FiledChoice<'a> {
    pub worker_id: WorkerId,
    pub word: OperatorsWord<'a>,
}

/// The operator's choice that holds a task now.
pub(crate) struct Choice {
    pub(crate) holder: String,
    pub(crate) holder_name: String,
    pub(crate) reason: String,
    /// When the line routing it was written.
    pub(crate) chosen_at: i64,
}

/// The operator's choice for task `id`, while it holds: the latest line
/// routing the task gave it to its holder on their word.
pub(crate) fn operators_choice(
    connection: &Connection,
    id: TaskId,
) -> Result<Option<Choice>, TaskStoreError> {
    Ok(connection
        .query_row(
            "SELECT t.assigned_worker_id, profile.name,
                    COALESCE(route.reason, 'chosen by the operator'), routed.occurred_at
             FROM tasks t
             JOIN worker_profiles profile ON profile.id = t.assigned_worker_id
             JOIN task_activity routed ON routed.sequence = (
                 SELECT max(entry.sequence) FROM task_activity entry
                 WHERE entry.task_id = t.id AND entry.kind IN ('assigned', 'unassigned'))
             LEFT JOIN task_routes route ON route.activity_sequence = routed.sequence
             WHERE t.id = ?1 AND t.removed_at IS NULL AND routed.kind = 'assigned'
               AND (routed.actor_kind = 'operator' OR route.operators_choice = 1)
               AND (route.worker_id IS NULL OR route.worker_id = t.assigned_worker_id)",
            [id.to_string()],
            |row| {
                Ok(Choice {
                    holder: row.get(0)?,
                    holder_name: row.get(1)?,
                    reason: row.get(2)?,
                    chosen_at: row.get(3)?,
                })
            },
        )
        .optional()?)
}

fn unproven(why: &str) -> TaskStoreError {
    TaskStoreError::OperatorsWordUnproven(why.to_owned())
}

/// The reason a pin on `word` carries, and when the operator said it, once
/// Swarm has confirmed it is theirs.
fn confirmed(
    connection: &Connection,
    actor: &TaskActivityActor,
    word: OperatorsWord<'_>,
) -> Result<(String, i64), TaskStoreError> {
    match word {
        OperatorsWord::Relayed(said) => {
            let said = said.trim();
            if said.is_empty() || said.chars().count() > MAX_CHOSEN_WORDS_CHARS {
                return Err(unproven(&format!(
                    "Give the operator's words naming the worker, 1 to {MAX_CHOSEN_WORDS_CHARS} \
                     characters."
                )));
            }
            let relayer = match (actor.kind, actor.id.as_deref()) {
                (TaskActivityActorKind::Worker, Some(worker)) => connection
                    .query_row(
                        concat!(
                            "SELECT name FROM worker_profiles WHERE id = ?1 AND ",
                            crate::worker_word::word_counts!("?1"),
                            " = 1"
                        ),
                        [worker],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?,
                _ => None,
            };
            let relayer = relayer.ok_or_else(|| {
                unproven(
                    "Only a worker whose word the operator made count as theirs relays their \
                     choice of worker in their words. Cite their message or decision instead: \
                     \"message <full id>\" or \"decision <full id>\".",
                )
            })?;
            let now = connection.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
            Ok((
                format!("chosen by the operator, relayed by {relayer}: \u{201c}{said}\u{201d}"),
                now,
            ))
        }
        OperatorsWord::Message(message) => {
            if !crate::worker_word::speaks_for_the_operator(connection, message)? {
                return Err(unproven(
                    "That message is not one Swarm marks operator_word: only a message to Queen \
                     from a worker whose word counts as the operator's carries their choice.",
                ));
            }
            let message = message.trim().to_ascii_lowercase();
            let said_at = connection.query_row(
                "SELECT created_at FROM task_messages WHERE id = ?1",
                [&message],
                |row| row.get(0),
            )?;
            Ok((
                format!("chosen by the operator, in message {message}"),
                said_at,
            ))
        }
        OperatorsWord::Decision(decision) => {
            let resolved = match DecisionRequestId::from_str(decision.trim()) {
                Ok(id) => crate::queen_grants::operator_resolved(connection, id)?
                    .then_some(id)
                    .map(|id| {
                        connection.query_row(
                            "SELECT resolved_at FROM decision_requests
                             WHERE id = ?1 AND granted_by_queen IS NULL",
                            [id.to_string()],
                            |row| row.get::<_, Option<i64>>(0),
                        )
                    })
                    .transpose()?
                    .flatten()
                    .map(|at| (id, at)),
                Err(_) => None,
            };
            let (id, said_at) = resolved.ok_or_else(|| {
                unproven(
                    "That is not a decision the operator resolved in this Hive and nobody \
                     superseded. A card Queen granted is not their word.",
                )
            })?;
            Ok((format!("chosen by the operator, in decision {id}"), said_at))
        }
    }
}

/// Pins task `id` to the worker the operator chose, inside a transaction that
/// already holds the task.
pub(crate) fn pin_operators_choice(
    transaction: &Transaction<'_>,
    id: TaskId,
    worker_id: WorkerId,
    actor: &TaskActivityActor,
    word: OperatorsWord<'_>,
) -> Result<String, TaskStoreError> {
    let (reason, said_at) = confirmed(transaction, actor, word)?;
    // An older word does not undo a newer choice: the operator changes it.
    if let Some(choice) = operators_choice(transaction, id)?
        && choice.holder != worker_id.to_string()
        && choice.chosen_at > said_at
    {
        return Err(TaskStoreError::OperatorsChoiceHolds {
            worker: choice.holder_name,
            reason: choice.reason,
        });
    }
    pin_within(transaction, id, worker_id, actor, &reason, true)?;
    Ok(reason)
}

impl TaskStore {
    /// Gives task `id` to the worker the operator chose, whatever kind of
    /// workers its repository has and whatever that worker is doing. The pin
    /// holds against Queen and Swarm's own routing (ADR 0333).
    ///
    /// # Errors
    /// Refuses a word Swarm cannot confirm is the operator's, and one older
    /// than the operator's present choice of another worker, and propagates
    /// assignment and persistence failures.
    pub fn pin_by_operators_word_as(
        &self,
        id: TaskId,
        worker_id: WorkerId,
        word: OperatorsWord<'_>,
        actor: &TaskActivityActor,
    ) -> Result<(Task, TaskRouting), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let reason = pin_operators_choice(&transaction, id, worker_id, actor, word)?;
        transaction.commit()?;
        drop(connection);
        Ok((self.get_task(id)?, TaskRouting::Pinned { reason }))
    }
}

/// Holds Queen's routing of task `id` to the operator's choice (ADR 0333).
/// `None` lets it go on: nothing the operator chose holds the task, or the
/// actor is the operator. Routing to the worker they chose pins it again with
/// their reason, so their choice is still the latest line.
pub(crate) fn hold_to_operators_choice(
    transaction: &Transaction<'_>,
    id: TaskId,
    worker_id: WorkerId,
    actor: &TaskActivityActor,
) -> Result<Option<TaskRouting>, TaskStoreError> {
    if actor.kind == TaskActivityActorKind::Operator {
        return Ok(None);
    }
    let Some(choice) = operators_choice(transaction, id)? else {
        return Ok(None);
    };
    if choice.holder != worker_id.to_string() {
        return Err(TaskStoreError::OperatorsChoiceHolds {
            worker: choice.holder_name,
            reason: choice.reason,
        });
    }
    pin_within(transaction, id, worker_id, actor, &choice.reason, true)?;
    Ok(Some(TaskRouting::Pinned {
        reason: choice.reason,
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use swarm_domain::{
        MustNotTouchPatterns, ProviderKind, Task, TaskActivityActor, TaskId, TaskPriority,
        TaskState, WorkerId, WorkerProfile, WorkerSessionId,
    };

    use super::{FiledChoice, OperatorsWord};
    use crate::{MessageEnd, TaskFiling, TaskRouting, TaskStore, TaskStoreError};

    const REPOSITORY: &str = "/projects/petal/.git";

    /// Three workers of one kind in one repository, the third kept out of
    /// shared work, and a fourth elsewhere whose word counts as the
    /// operator's.
    struct Hive {
        store: TaskStore,
        queen: TaskActivityActor,
        first: WorkerProfile,
        second: WorkerProfile,
        third: WorkerProfile,
        scout: WorkerProfile,
        now: i64,
    }

    fn hive() -> Hive {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/projects/queen").unwrap();
        let worker = |name: &str, folder: &str, at: i64| {
            store
                .create_worker(name, ProviderKind::ClaudeCode, folder, false, at)
                .unwrap()
        };
        let first = worker("Petal", "/projects/petal", 1);
        let second = worker("Petal 2", "/projects/petal-2", 2);
        let third = worker("Petal 3", "/projects/petal-3", 3);
        for petal in [&first, &second, &third] {
            store
                .set_worker_repository(petal.id, Some(REPOSITORY))
                .unwrap();
        }
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_profiles SET no_shared_work = 1 WHERE id = ?1",
                [third.id.to_string()],
            )
            .unwrap();
        let scout = worker("Scout", "/projects", 4);
        let now: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap();
        store.set_worker_word(scout.id, true, now - 60).unwrap();
        Hive {
            store,
            queen: TaskActivityActor::worker(queen.id),
            first,
            second,
            third,
            scout,
            now,
        }
    }

    fn live(hive: &Hive, worker: &WorkerProfile) -> WorkerSessionId {
        let session = WorkerSessionId::new();
        hive.store.bind_worker_session(worker.id, session).unwrap();
        session
    }

    fn file(
        hive: &Hive,
        title: &str,
        choice: Option<FiledChoice<'_>>,
        by: &WorkerProfile,
    ) -> Result<Task, TaskStoreError> {
        hive.store.file_task_as(
            &TaskFiling {
                title,
                description: "",
                priority: TaskPriority::Normal,
                workspace: "/projects/petal",
                must_not_touch: &MustNotTouchPatterns::default(),
                importance: None,
                choice,
            },
            &TaskActivityActor::worker(by.id),
        )
    }

    fn ready(hive: &Hive, title: &str) -> TaskId {
        let task = hive.store.create_task(title, "/projects/petal").unwrap();
        hive.store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        task.id
    }

    fn operator_pins(hive: &Hive, task: TaskId, worker: WorkerId) {
        hive.store
            .route_task_as(
                task,
                worker,
                Some("chosen by the operator"),
                &TaskActivityActor::operator(),
            )
            .unwrap();
    }

    /// Every routing line the task has, oldest first.
    fn routing(hive: &Hive, task: TaskId) -> Vec<String> {
        hive.store
            .connection()
            .unwrap()
            .prepare(
                "SELECT coalesce(note, '') FROM task_activity
                 WHERE task_id = ?1 AND kind IN ('assigned', 'unassigned') ORDER BY sequence",
            )
            .unwrap()
            .query_map([task.to_string()], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn holder(hive: &Hive, task: TaskId) -> Option<WorkerId> {
        hive.store.get_task(task).unwrap().assigned_worker_id
    }

    /// The operator, Dec 20: "We need a way that allows work to be assigned to
    /// a worker directly when explicitly asked". Four steps meant for one
    /// worker, kept out of shared work, were shared as each went Ready.
    #[test]
    fn a_task_filed_for_a_named_worker_goes_to_it_and_is_never_shared() {
        let hive = hive();
        let resting = HashSet::from([live(&hive, &hive.third), live(&hive, &hive.first)]);
        let named = FiledChoice {
            worker_id: hive.third.id,
            word: OperatorsWord::Relayed("Petal 3 runs all four steps"),
        };
        let task = file(&hive, "Step 1", Some(named), &hive.scout).unwrap();
        assert_eq!(task.assigned_worker_id, Some(hive.third.id));

        hive.store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        let pass = hive.store.settle_shared_work(hive.now, &resting).unwrap();
        assert_eq!(pass.handed_over, Vec::new());
        assert_eq!(pass.returned, Vec::new());
        assert_eq!(holder(&hive, task.id), Some(hive.third.id));
        let lines = routing(&hive, task.id);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("chosen by the operator, relayed by Scout"),
            "{lines:?}"
        );

        // Named while asleep, it waits for that worker.
        let asleep = FiledChoice {
            worker_id: hive.second.id,
            word: OperatorsWord::Relayed("Petal 2 takes this one"),
        };
        let waits = file(&hive, "Step 2", Some(asleep), &hive.scout).unwrap();
        hive.store
            .transition_task(waits.id, TaskState::Ready)
            .unwrap();
        hive.store.settle_shared_work(hive.now, &resting).unwrap();
        assert_eq!(holder(&hive, waits.id), Some(hive.second.id));
        assert!(!hive.store.task_is_shared(waits.id).unwrap());

        // A worker whose word is not the operator's cannot name one.
        let claimed = FiledChoice {
            worker_id: hive.second.id,
            word: OperatorsWord::Relayed("The operator said so"),
        };
        assert!(matches!(
            file(&hive, "Step 3", Some(claimed), &hive.first),
            Err(TaskStoreError::OperatorsWordUnproven(_))
        ));
    }

    /// Queen undid the operator's pins in two minutes: each move she made
    /// shared the task again or gave it to another worker.
    #[test]
    fn queen_cannot_share_move_or_unassign_what_the_operator_chose() {
        let hive = hive();
        let task = ready(&hive, "Step 3");
        operator_pins(&hive, task, hive.third.id);

        for (worker, pin) in [
            (hive.first.id, None),
            (hive.second.id, Some("Petal 2 is free")),
        ] {
            match hive.store.route_task_as(task, worker, pin, &hive.queen) {
                Err(TaskStoreError::OperatorsChoiceHolds { worker, reason }) => {
                    assert_eq!(worker, "Petal 3");
                    assert_eq!(reason, "chosen by the operator");
                }
                other => panic!("{other:?}"),
            }
        }
        let back = hive.store.held_task_for_shared(task).unwrap().unwrap_err();
        assert!(back.contains("The operator chose Petal 3"), "{back}");
        assert!(matches!(
            hive.store.unassign_task_as(task, &hive.queen),
            Err(TaskStoreError::OperatorsChoiceHolds { .. })
        ));
        assert_eq!(holder(&hive, task), Some(hive.third.id));

        // Routing it to the worker they chose keeps their choice.
        let (_, again) = hive
            .store
            .route_task_as(task, hive.third.id, None, &hive.queen)
            .unwrap();
        assert!(matches!(again, TaskRouting::Pinned { .. }), "{again:?}");
        assert!(
            hive.store
                .route_task_as(task, hive.first.id, None, &hive.queen)
                .is_err()
        );

        // The operator changes it, on the board.
        operator_pins(&hive, task, hive.first.id);
        assert_eq!(holder(&hive, task), Some(hive.first.id));
    }

    /// Blocked and back before anyone starts it, then started and set aside:
    /// a choice relayed for a worker kept out of shared work still holds.
    #[test]
    fn work_the_operator_chose_stays_through_its_moves() {
        let hive = hive();
        let resting = HashSet::from([live(&hive, &hive.third), live(&hive, &hive.first)]);
        let named = FiledChoice {
            worker_id: hive.third.id,
            word: OperatorsWord::Relayed("Petal 3 runs it"),
        };
        let task = file(&hive, "Step 2", Some(named), &hive.scout).unwrap().id;
        for to in [
            TaskState::Ready,
            TaskState::Blocked,
            TaskState::Ready,
            TaskState::Active,
            TaskState::Ready,
        ] {
            hive.store.transition_task(task, to).unwrap();
            let pass = hive.store.settle_shared_work(hive.now, &resting).unwrap();
            assert_eq!(pass.returned, Vec::new(), "{to:?}");
            assert_eq!(holder(&hive, task), Some(hive.third.id), "{to:?}");
        }
        let lines = routing(&hive, task);
        assert_eq!(lines.len(), 1, "{lines:?}");
    }

    /// The amendment of Dec 20: Queen could not pin on the operator's word,
    /// because every worker of the repository is the same kind, and the
    /// worker already had another task Active.
    #[test]
    fn queen_pins_on_the_operators_word_among_one_kind_and_a_busy_worker() {
        let hive = hive();
        let third = live(&hive, &hive.third);
        let busy = ready(&hive, "Step 2");
        hive.store.assign_task(busy, third).unwrap();
        hive.store.transition_task(busy, TaskState::Active).unwrap();
        let task = ready(&hive, "Step 4");
        hive.store
            .route_task_as(task, hive.third.id, Some("continuity"), &hive.queen)
            .unwrap();
        assert!(
            hive.store.task_is_shared(task).unwrap(),
            "her own pin is declined"
        );

        // Not the operator's word: a message nobody marked, a decision that
        // does not exist, and words Queen relays herself.
        let claim = hive
            .store
            .send_task_message(
                task,
                MessageEnd::worker(hive.first.id),
                MessageEnd::queen(),
                "Petal 3 should do it",
                hive.now,
            )
            .unwrap();
        for word in [
            OperatorsWord::Message(&claim.id),
            OperatorsWord::Decision("01a293f2-1cea-7432-8eb7-28a5fe9ee064"),
            OperatorsWord::Relayed("The operator wants Petal 3"),
        ] {
            assert!(
                matches!(
                    hive.store
                        .pin_by_operators_word_as(task, hive.third.id, word, &hive.queen),
                    Err(TaskStoreError::OperatorsWordUnproven(_))
                ),
                "{word:?}"
            );
        }

        let word = hive
            .store
            .send_task_message(
                task,
                MessageEnd::worker(hive.scout.id),
                MessageEnd::queen(),
                "The operator: Petal 3 runs all four",
                hive.now,
            )
            .unwrap();
        let cited = format!("Source: message {}", word.id);
        let (pinned, routing) = hive
            .store
            .pin_by_operators_word_as(
                task,
                hive.third.id,
                OperatorsWord::cited(&cited).unwrap(),
                &hive.queen,
            )
            .unwrap();
        assert_eq!(pinned.assigned_worker_id, Some(hive.third.id));
        assert!(matches!(routing, TaskRouting::Pinned { .. }), "{routing:?}");
        assert!(
            matches!(
                hive.store
                    .route_task_as(task, hive.first.id, None, &hive.queen),
                Err(TaskStoreError::OperatorsChoiceHolds { .. })
            ),
            "and it holds as the operator's own pin does"
        );
        let back = hive.store.held_task_for_shared(task).unwrap().unwrap_err();
        assert!(back.contains("The operator chose Petal 3"), "{back}");
        assert!(matches!(
            hive.store.unassign_task_as(task, &hive.queen),
            Err(TaskStoreError::OperatorsChoiceHolds { .. })
        ));
    }

    /// The board's pins from before this change are the operator's choice.
    #[test]
    fn the_operators_earlier_pins_are_their_choice() {
        let hive = hive();
        let task = ready(&hive, "Pinned");
        operator_pins(&hive, task, hive.third.id);
        let mut connection = hive.store.connection().unwrap();
        connection
            .execute("UPDATE task_routes SET operators_choice = 0", [])
            .unwrap();
        let transaction = connection.transaction().unwrap();
        super::migrate_operators_choice(&transaction, 1).unwrap();
        let choice: i64 = transaction
            .query_row(
                "SELECT operators_choice FROM task_routes WHERE task_id = ?1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(choice, 1);
    }

    #[test]
    fn a_source_is_cited_as_a_note_cites_it() {
        assert_eq!(
            OperatorsWord::cited("Source: message 01a293f2-1cea"),
            Some(OperatorsWord::Message("01a293f2-1cea"))
        );
        assert_eq!(
            OperatorsWord::cited("decision 01a2"),
            Some(OperatorsWord::Decision("01a2"))
        );
        assert_eq!(OperatorsWord::cited("Scout said so"), None);
    }
}
