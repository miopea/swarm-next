//! When a task is due and who it affects, confirmed and proposed (ADR 0263).
//!
//! Anybody who files or works on a task may propose either fact. The ranking
//! (ADR 0262) reads only what Queen or the operator confirmed. They confirm by
//! saying so, by setting the fact themselves, or by moving the draft on.

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{
    ControlRoomEventKind, ImportanceChange, ProposedImportance, TaskActivityActor,
    TaskActivityActorKind, TaskDueDate, TaskId, TaskImpact, importance_in_words,
};

use crate::ready_order::{note, refresh, valid_reason};
use crate::{TaskStore, TaskStoreError, insert_control_room_event};

pub(crate) fn migrate_task_importance(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "-- A task with no row has no due date, no impact and no proposal.
         CREATE TABLE IF NOT EXISTS task_importance (
             task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
             due_on TEXT CHECK (due_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
             impact TEXT CHECK (impact IN
                 ('broken_now', 'security', 'dated_launch', 'improvement', 'tidy_up')),
             proposed_due_on TEXT CHECK (proposed_due_on GLOB
                 '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
             proposed_impact TEXT CHECK (proposed_impact IN
                 ('broken_now', 'security', 'dated_launch', 'improvement', 'tidy_up')),
             proposed_reason TEXT CHECK (length(proposed_reason) BETWEEN 1 AND 500),
             proposed_by TEXT,
             proposed_at INTEGER,
             -- A proposal names a fact, why, and when, or there is none.
             CHECK ((proposed_at IS NULL) = (proposed_reason IS NULL)),
             CHECK ((proposed_at IS NULL) = (proposed_due_on IS NULL AND proposed_impact IS NULL))
         );",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// What the task aliased `$task` says about its importance, as JSON, or NULL
/// when its record says nothing.
macro_rules! importance_json {
    ($task:literal) => {
        concat!(
            "(SELECT json_object('due_on', known.due_on, 'impact', known.impact,
                 'proposed', CASE WHEN known.proposed_at IS NOT NULL THEN json_object(
                     'due_on', known.proposed_due_on, 'impact', known.proposed_impact,
                     'reason', known.proposed_reason, 'at', known.proposed_at,
                     'by', (SELECT proposer.name FROM worker_profiles proposer
                            WHERE proposer.id = known.proposed_by)) END)
              FROM task_importance known WHERE known.task_id = ",
            $task,
            ".id AND (known.due_on IS NOT NULL OR known.impact IS NOT NULL
                      OR known.proposed_at IS NOT NULL))"
        )
    };
}
pub(crate) use importance_json;

/// What is stored about one task.
#[derive(Default)]
struct Known {
    due_on: Option<TaskDueDate>,
    impact: Option<TaskImpact>,
    proposed: Option<ProposedImportance>,
    proposed_by: Option<String>,
    proposed_at: Option<i64>,
}

impl Known {
    /// Drops what of the proposal now has an answer, and the rest of it once
    /// nothing is left to decide.
    fn answer(&mut self, due_on: bool, impact: bool) {
        let Some(proposal) = &mut self.proposed else {
            return;
        };
        if due_on {
            proposal.due_on = None;
        }
        if impact {
            proposal.impact = None;
        }
        if proposal.due_on.is_none() && proposal.impact.is_none() {
            self.proposed = None;
            self.proposed_by = None;
            self.proposed_at = None;
        }
    }
}

fn known(transaction: &Transaction<'_>, task_id: TaskId) -> Result<Known, TaskStoreError> {
    let row = transaction
        .query_row(
            "SELECT due_on, impact, proposed_due_on, proposed_impact, proposed_reason,
                    proposed_by, proposed_at
             FROM task_importance WHERE task_id = ?1",
            [task_id.to_string()],
            |row| {
                Ok((
                    [row.get(0)?, row.get(2)?],
                    [row.get(1)?, row.get(3)?],
                    row.get::<_, Option<String>>(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .optional()?;
    let Some((dates, impacts, reason, proposed_by, proposed_at)) = row else {
        return Ok(Known::default());
    };
    let [due_on, proposed_due_on] = dates;
    let [impact, proposed_impact] = impacts;
    let proposed_due_on = read_due_date(proposed_due_on)?;
    let proposed_impact = read_impact(proposed_impact)?;
    Ok(Known {
        due_on: read_due_date(due_on)?,
        impact: read_impact(impact)?,
        proposed: reason.map(|reason| ProposedImportance {
            due_on: proposed_due_on,
            impact: proposed_impact,
            reason,
        }),
        proposed_by,
        proposed_at,
    })
}

pub(crate) fn read_due_date(stored: Option<String>) -> Result<Option<TaskDueDate>, TaskStoreError> {
    stored
        .map(|date| {
            date.parse()
                .map_err(|_| TaskStoreError::IntegrityFailure(format!("task due date: {date}")))
        })
        .transpose()
}

pub(crate) fn read_impact(stored: Option<String>) -> Result<Option<TaskImpact>, TaskStoreError> {
    stored
        .map(|name| {
            TaskImpact::from_name(&name)
                .ok_or_else(|| TaskStoreError::IntegrityFailure(format!("task impact: {name}")))
        })
        .transpose()
}

fn keep(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    known: &Known,
) -> Result<(), TaskStoreError> {
    let proposed = known.proposed.as_ref();
    transaction.execute(
        "INSERT INTO task_importance (task_id, due_on, impact, proposed_due_on, proposed_impact,
                                      proposed_reason, proposed_by, proposed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(task_id) DO UPDATE SET
             due_on = excluded.due_on, impact = excluded.impact,
             proposed_due_on = excluded.proposed_due_on,
             proposed_impact = excluded.proposed_impact,
             proposed_reason = excluded.proposed_reason,
             proposed_by = excluded.proposed_by, proposed_at = excluded.proposed_at",
        params![
            task_id.to_string(),
            known.due_on.map(|date| date.to_string()),
            known.impact.map(TaskImpact::name),
            proposed.and_then(|facts| facts.due_on.map(|date| date.to_string())),
            proposed.and_then(|facts| facts.impact.map(TaskImpact::name)),
            proposed.map(|facts| facts.reason.as_str()),
            known.proposed_by,
            known.proposed_at,
        ],
    )?;
    Ok(())
}

/// Records a proposal in `transaction`. What the task already says is not
/// proposed again. Whether anything was left to propose.
///
/// It writes no line on the history: the proposal itself says who, when and
/// why, and the line comes with its answer.
pub(crate) fn propose(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    proposal: &ProposedImportance,
    actor: &TaskActivityActor,
    now: i64,
) -> Result<bool, TaskStoreError> {
    let reason = valid_reason(&proposal.reason)?;
    let mut known = known(transaction, task_id)?;
    let news = ProposedImportance {
        due_on: proposal.due_on.filter(|date| known.due_on != Some(*date)),
        impact: proposal
            .impact
            .filter(|impact| known.impact != Some(*impact)),
        reason: reason.to_owned(),
    };
    if news.due_on.is_none() && news.impact.is_none() {
        return Ok(false);
    }
    known.proposed = Some(news);
    known.proposed_by.clone_from(&actor.id);
    known.proposed_at = Some(now);
    keep(transaction, task_id, &known)?;
    Ok(true)
}

/// Takes a proposal as it stands, when there is one. Whether there was.
fn confirm(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    actor: &TaskActivityActor,
) -> Result<bool, TaskStoreError> {
    let mut known = known(transaction, task_id)?;
    let Some(proposal) = known.proposed.clone() else {
        return Ok(false);
    };
    known.due_on = proposal.due_on.or(known.due_on);
    known.impact = proposal.impact.or(known.impact);
    known.answer(true, true);
    keep(transaction, task_id, &known)?;
    let facts = importance_in_words(proposal.due_on, proposal.impact);
    note(
        transaction,
        task_id,
        actor,
        &format!("Confirmed as proposed, {facts}: {}", proposal.reason),
    )?;
    Ok(true)
}

/// A draft that Queen or the operator moves on takes its proposal with it:
/// they have just read the task and accepted it. Anybody else's move leaves
/// the proposal waiting for them.
pub(crate) fn confirm_with_the_draft(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    actor: &TaskActivityActor,
) -> Result<(), TaskStoreError> {
    let accepts: bool = match actor.kind {
        TaskActivityActorKind::Operator => true,
        TaskActivityActorKind::Worker => transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM worker_profiles WHERE id = ?1 AND role = 'queen')",
            [actor.id.as_deref()],
            |row| row.get(0),
        )?,
        _ => false,
    };
    if accepts {
        confirm(transaction, task_id, actor)?;
    }
    Ok(())
}

/// Applies a change to the due date and the impact, and says what it did. A
/// proposal it answers is gone, and named when the answer differs from it.
pub(crate) fn change_facts(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    change: ImportanceChange,
) -> Result<Vec<String>, TaskStoreError> {
    if change.due_on.is_keep() && change.impact.is_keep() {
        return Ok(Vec::new());
    }
    let mut known = known(transaction, task_id)?;
    let was = (known.due_on, known.impact);
    known.due_on = change.due_on.apply(was.0);
    known.impact = change.impact.apply(was.1);
    let mut said = Vec::new();
    if known.due_on != was.0 {
        said.push(match (was.0, known.due_on) {
            (None, Some(date)) => format!("Due {date}"),
            (Some(old), Some(date)) => format!("Due date moved from {old} to {date}"),
            (old, None) => format!(
                "Due date taken off{}",
                old.map_or_else(String::new, |old| format!(", was {old}"))
            ),
        });
    }
    if known.impact != was.1 {
        said.push(known.impact.map_or_else(
            || "No longer says who it affects".to_owned(),
            |impact| format!("Marked {}", impact.label()),
        ));
    }
    let declined = known.proposed.as_ref().and_then(|proposal| {
        let due_on = proposal
            .due_on
            .filter(|date| !change.due_on.is_keep() && known.due_on != Some(*date));
        let impact = proposal
            .impact
            .filter(|impact| !change.impact.is_keep() && known.impact != Some(*impact));
        (due_on.is_some() || impact.is_some())
            .then(|| format!("Not as proposed, {}", importance_in_words(due_on, impact)))
    });
    said.extend(declined);
    known.answer(!change.due_on.is_keep(), !change.impact.is_keep());
    keep(transaction, task_id, &known)?;
    Ok(said)
}

impl TaskStore {
    /// Proposes when an open task is due or who it affects, for Queen or the
    /// operator to confirm. Whether it says anything the task does not.
    ///
    /// # Errors
    /// Refuses a task that is gone or closed, a proposal that names neither
    /// fact, and an empty or overlong reason.
    pub fn propose_task_importance(
        &self,
        task_id: TaskId,
        proposal: &ProposedImportance,
        actor: &TaskActivityActor,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let open: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE id = ?1 AND removed_at IS NULL
                 AND state NOT IN ('completed', 'abandoned'))",
            [task_id.to_string()],
            |row| row.get(0),
        )?;
        if !open {
            return Err(TaskStoreError::NotFound);
        }
        let proposed = propose(&transaction, task_id, proposal, actor, now)?;
        if proposed {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(proposed)
    }

    /// Confirms what was proposed about a task, as it was proposed. Whether
    /// anything was.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn confirm_task_importance(
        &self,
        task_id: TaskId,
        actor: &TaskActivityActor,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let confirmed = confirm(&transaction, task_id, actor)?;
        if confirmed {
            refresh(&transaction, now)?;
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(confirmed)
    }

    /// Corrects how important a task is, with the reason on its history.
    /// Setting what it already is writes nothing.
    ///
    /// # Errors
    /// Refuses a task that is gone, and an empty or overlong reason.
    pub fn set_task_importance(
        &self,
        task_id: TaskId,
        change: ImportanceChange,
        actor: &TaskActivityActor,
        reason: &str,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let reason = valid_reason(reason)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let was: String = transaction
            .query_row(
                "SELECT priority FROM tasks WHERE id = ?1 AND removed_at IS NULL",
                [task_id.to_string()],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(TaskStoreError::NotFound)?;
        let mut said = Vec::new();
        if let Some(priority) = change.priority.map(|priority| priority.to_string())
            && priority != was
        {
            transaction.execute(
                "UPDATE tasks SET priority = ?2, updated_at = unixepoch() WHERE id = ?1",
                params![task_id.to_string(), priority],
            )?;
            said.push(format!("Priority changed from {was} to {priority}"));
        }
        said.extend(change_facts(&transaction, task_id, change)?);
        if !said.is_empty() {
            let said = said.join(". ");
            note(&transaction, task_id, actor, &format!("{said}: {reason}"))?;
            refresh(&transaction, now)?;
        }
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(())
    }

    /// The open tasks past Draft whose proposal nobody has answered, oldest
    /// first. A draft's proposal is answered when the draft is routed.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn unanswered_importance(&self) -> Result<Vec<UnansweredImportance>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT t.id, t.title, t.state, t.priority, standing.proposed_due_on,
                    standing.proposed_impact, standing.proposed_reason, proposer.name,
                    standing.proposed_at
             FROM tasks t JOIN task_importance standing ON standing.task_id = t.id
             LEFT JOIN worker_profiles proposer ON proposer.id = standing.proposed_by
             WHERE standing.proposed_at IS NOT NULL AND t.removed_at IS NULL
               AND t.state NOT IN ('draft', 'completed', 'abandoned')
               AND t.hive_id = (SELECT hive_id FROM local_hive_identity WHERE singleton = 1)
             ORDER BY standing.proposed_at, t.id LIMIT 64",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    UnansweredImportance {
                        task_id: row.get(0)?,
                        title: row.get(1)?,
                        state: row.get(2)?,
                        priority: row.get(3)?,
                        proposed: String::new(),
                        reason: row.get(6)?,
                        proposed_by: row.get(7)?,
                        proposed_at: row.get(8)?,
                    },
                    row.get(4)?,
                    row.get(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(task, due_on, impact)| {
                Ok(UnansweredImportance {
                    proposed: importance_in_words(read_due_date(due_on)?, read_impact(impact)?),
                    ..task
                })
            })
            .collect()
    }
}

/// An open task with a proposal that waits for Queen.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct UnansweredImportance {
    pub task_id: String,
    pub title: String,
    pub state: String,
    pub priority: String,
    /// The facts in words, such as "due 2026-12-15, broken for people now".
    pub proposed: String,
    pub reason: String,
    pub proposed_by: Option<String>,
    pub proposed_at: i64,
}

/// Reads what [`importance_json`] wrote in column `index`.
pub(crate) fn importance_from(
    json: &str,
    index: usize,
) -> rusqlite::Result<swarm_domain::TaskImportance> {
    serde_json::from_str(json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        FactChange, ProviderKind, TaskDetailsUpdate, TaskImportance, TaskPriority, TaskState,
    };

    use super::*;
    use crate::TaskFiling;

    fn proposal(due_on: Option<&str>, impact: Option<TaskImpact>) -> ProposedImportance {
        ProposedImportance {
            due_on: due_on.map(|date| date.parse().unwrap()),
            impact,
            reason: "The launch plan names it".to_owned(),
        }
    }

    fn filed(store: &TaskStore, importance: &ProposedImportance) -> TaskId {
        store
            .file_task_as(
                &TaskFiling {
                    title: "Pin the launch post",
                    description: "",
                    priority: TaskPriority::Normal,
                    workspace: "/work/petal",
                    must_not_touch: &swarm_domain::MustNotTouchPatterns::default(),
                    importance: Some(importance),
                    choice: None,
                },
                &TaskActivityActor::operator(),
            )
            .unwrap()
            .id
    }

    fn importance(store: &TaskStore, task: TaskId) -> Option<TaskImportance> {
        store.get_task(task).unwrap().importance
    }

    fn notes(store: &TaskStore, task: TaskId) -> Vec<String> {
        store
            .connection()
            .unwrap()
            .prepare(
                "SELECT note FROM task_activity WHERE task_id = ?1 AND kind = 'noted'
                 ORDER BY sequence",
            )
            .unwrap()
            .query_map([task.to_string()], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn change(json: serde_json::Value) -> ImportanceChange {
        serde_json::from_value(json).unwrap()
    }

    /// Queen reads a draft before she routes it, so moving it on accepts what
    /// it says. A move nobody read it for does not.
    #[test]
    fn moving_a_draft_on_confirms_what_was_proposed_only_for_queen_and_the_operator() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/work/petal", false, 1)
            .unwrap();
        let wanted = proposal(Some("2026-12-15"), Some(TaskImpact::DatedLaunch));
        for (actor, accepts) in [
            (TaskActivityActor::operator(), true),
            (TaskActivityActor::worker(queen.id), true),
            (TaskActivityActor::worker(worker.id), false),
            (TaskActivityActor::system(), false),
        ] {
            let task = filed(&store, &wanted);
            let before = importance(&store, task).unwrap();
            assert_eq!((before.due_on, before.impact), (None, None));
            assert_eq!(before.proposed.unwrap().facts, wanted);
            assert!(notes(&store, task).is_empty());
            store
                .transition_task_with_note_as(task, TaskState::Ready, "", &actor)
                .unwrap();
            let after = importance(&store, task).unwrap();
            assert_eq!(after.proposed.is_none(), accepts, "{actor:?}");
            assert_eq!(after.due_on.is_some(), accepts, "{actor:?}");
            if accepts {
                assert_eq!(
                    notes(&store, task),
                    [
                        "Confirmed as proposed, due 2026-12-15, needed for a launch: The launch plan names it"
                    ]
                );
            }
        }
    }

    /// A proposal on work past Draft waits for an answer, and whatever Queen
    /// sets is the answer, including none.
    #[test]
    fn a_proposal_on_ready_work_is_listed_until_it_is_answered() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/work/petal", false, 1)
            .unwrap();
        let by = TaskActivityActor::worker(worker.id);
        let task = store.create_task("Fix the menu", "/work/petal").unwrap().id;
        store.transition_task(task, TaskState::Ready).unwrap();
        let both = proposal(Some("2026-12-15"), Some(TaskImpact::BrokenNow));
        assert!(store.propose_task_importance(task, &both, &by, 50).unwrap());
        let listed = store.unanswered_importance().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].proposed, "due 2026-12-15, broken for people now");
        assert_eq!(listed[0].proposed_by.as_deref(), Some("Petal"));
        assert_eq!(listed[0].proposed_at, 50);

        // She answers the date and not who it affects, so that still waits.
        let queen = TaskActivityActor::operator();
        let set = |json, reason| {
            store
                .set_task_importance(task, change(json), &queen, reason, 60)
                .unwrap();
        };
        set(
            serde_json::json!({ "due_on": "2026-12-20" }),
            "The plan moved",
        );
        assert_eq!(
            store.unanswered_importance().unwrap()[0].proposed,
            "broken for people now"
        );
        assert_eq!(
            notes(&store, task),
            ["Due 2026-12-20. Not as proposed, due 2026-12-15: The plan moved"]
        );
        set(
            serde_json::json!({ "impact": null }),
            "Only a test page shows it",
        );
        assert!(store.unanswered_importance().unwrap().is_empty());
        let known = importance(&store, task).unwrap();
        assert_eq!(known.due_on.unwrap().to_string(), "2026-12-20");
        assert_eq!((known.impact, known.proposed), (None, None));
        assert_eq!(
            notes(&store, task)[1],
            "Not as proposed, broken for people now: Only a test page shows it"
        );
        // Nothing left to say, so nothing is proposed.
        let known = proposal(Some("2026-12-20"), None);
        assert!(
            !store
                .propose_task_importance(task, &known, &by, 70)
                .unwrap()
        );
        assert!(store.unanswered_importance().unwrap().is_empty());
    }

    #[test]
    fn a_proposal_is_confirmed_as_it_stands_and_keeps_what_it_did_not_name() {
        let store = TaskStore::in_memory().unwrap();
        let task = store.create_task("Fix the menu", "/work/petal").unwrap().id;
        store.transition_task(task, TaskState::Ready).unwrap();
        let actor = TaskActivityActor::operator();
        assert!(!store.confirm_task_importance(task, &actor, 10).unwrap());
        let dated = change(serde_json::json!({ "due_on": "2026-12-15" }));
        store
            .set_task_importance(task, dated, &actor, "The plan", 10)
            .unwrap();
        let broken = proposal(None, Some(TaskImpact::BrokenNow));
        store
            .propose_task_importance(task, &broken, &actor, 20)
            .unwrap();
        assert!(store.confirm_task_importance(task, &actor, 30).unwrap());
        let known = importance(&store, task).unwrap();
        assert_eq!(known.due_on.unwrap().to_string(), "2026-12-15");
        assert_eq!(known.impact, Some(TaskImpact::BrokenNow));
        assert_eq!(known.proposed, None);
        assert_eq!(
            store
                .get_task(task)
                .unwrap()
                .ready_order
                .unwrap()
                .reason
                .as_str(),
            "broken for people now",
            "confirming it moves it"
        );
    }

    /// The operator edits the same facts on the board, and an edit of another
    /// field leaves them and any proposal alone.
    #[test]
    fn the_operators_edit_sets_moves_and_takes_off_a_due_date() {
        let store = TaskStore::in_memory().unwrap();
        let task = filed(&store, &proposal(None, Some(TaskImpact::TidyUp)));
        let edit = |update: &TaskDetailsUpdate| {
            store
                .update_task_details_as(task, update, &TaskActivityActor::operator())
                .unwrap()
        };
        edit(&TaskDetailsUpdate {
            title: Some("Pin it".to_owned()),
            ..TaskDetailsUpdate::default()
        });
        assert!(importance(&store, task).unwrap().proposed.is_some());
        for due_on in [
            FactChange::Set("2026-12-15".parse().unwrap()),
            FactChange::Set("2026-12-18".parse().unwrap()),
            FactChange::Clear,
        ] {
            edit(&TaskDetailsUpdate {
                due_on,
                ..TaskDetailsUpdate::default()
            });
        }
        assert_eq!(
            notes(&store, task),
            [
                "Due 2026-12-15",
                "Due date moved from 2026-12-15 to 2026-12-18",
                "Due date taken off, was 2026-12-18"
            ]
        );
        edit(&TaskDetailsUpdate {
            impact: FactChange::Set(TaskImpact::Improvement),
            ..TaskDetailsUpdate::default()
        });
        let known = importance(&store, task).unwrap();
        assert_eq!(known.impact, Some(TaskImpact::Improvement));
        assert_eq!(known.proposed, None, "the operator's word answers it");
    }

    #[test]
    fn a_closed_task_takes_no_proposal_and_one_needs_a_reason() {
        let store = TaskStore::in_memory().unwrap();
        let task = store.create_task("Fix the menu", "/work/petal").unwrap().id;
        let actor = TaskActivityActor::operator();
        let mut unsaid = proposal(Some("2026-12-15"), None);
        unsaid.reason = " ".to_owned();
        assert!(matches!(
            store.propose_task_importance(task, &unsaid, &actor, 1),
            Err(TaskStoreError::InvalidPlacingReason)
        ));
        store.transition_task(task, TaskState::Abandoned).unwrap();
        let dated = proposal(Some("2026-12-15"), None);
        assert!(matches!(
            store.propose_task_importance(task, &dated, &actor, 1),
            Err(TaskStoreError::NotFound)
        ));
    }
}
