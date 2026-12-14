//! A release that waits for one command card's run, not for its whole task
//! (ADR 0296).
//!
//! A hold on a task ends only when that task is done. When what the release
//! waits for is one step of it, such as a card that releases a migration
//! before the task's own last step, every release held on the task waits for
//! that last step too. A card hold ends when the card's command has run and
//! the worker that ran it has written on its task since the run started: its
//! read-back, which the notice quotes, since Swarm cannot tell whether the
//! command did what it was for.
//!
//! It also ends when the card cannot run any more: withdrawn, answered
//! without granting its command, or its task closed. A task completed ends it
//! as done, as a hold on that task would.
//!
//! While three or more parked tasks of one repository wait for the same thing,
//! Queen's board listing says so, with the oldest hold's age, so a hold that
//! has turned into a queue is weighed rather than found.

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use swarm_domain::{
    DecisionRequestId, TaskActivityActor, TaskId, TaskPrerequisiteError, TaskState,
};

use crate::release_cards::excerpt;
use crate::release_holds::{
    MAX_RELEASE_DATE_REASON_BYTES, release_hold_covers, release_hold_stands, release_line,
};
use crate::shared_tasks::{parse_task_id, repository_label};
use crate::{TaskStore, TaskStoreError, task_prerequisites};

/// How many parked tasks of one repository waiting for the same thing make a
/// hold worth Queen's notice. One or two is a task shipping after a sibling,
/// what a hold is for. Each of the four holds that reached three by
/// 2026-12-14 was a repository's releases queuing behind one piece of work,
/// and the largest reached 3 three hours before it reached 12.
pub const CROWDED_HOLD_TASKS: i64 = 3;

/// How much of a card's title, or of a read-back, a notice quotes.
const MAX_QUOTED_CHARS: usize = 160;

pub(crate) fn migrate_release_card_holds(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS release_card_holds (
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             -- The command card whose run, read back, ends the wait.
             decision_id TEXT NOT NULL REFERENCES decision_requests(id) ON DELETE CASCADE,
             reason TEXT NOT NULL CHECK (length(CAST(reason AS BLOB)) BETWEEN 1 AND 2048),
             actor_kind TEXT NOT NULL CHECK (actor_kind IN ('operator', 'worker')),
             actor_id TEXT,
             created_at INTEGER NOT NULL,
             -- When Swarm found it ended and told whoever releases the work.
             ended_at INTEGER,
             PRIMARY KEY (task_id, decision_id)
         ) WITHOUT ROWID;",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Whether the card aliased `$card` has run and been read back: its grant was
/// spent, Swarm saw the run over, and the worker that ran it has moved or
/// noted the card's task since the run started.
macro_rules! card_read_back {
    ($card:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM decision_command_grants ran
              JOIN task_activity read_back ON read_back.task_id = ran.task_id
               AND read_back.actor_kind = 'worker' AND read_back.actor_id = ran.worker_id
               AND read_back.kind IN ('state_changed', 'noted')
               AND read_back.occurred_at > ran.consumed_at
              WHERE ran.decision_id = ",
            $card,
            ".id AND ran.consumed_at IS NOT NULL AND ran.run_settled_at IS NOT NULL)"
        )
    };
}

/// Whether the card aliased `$card` can still end a hold by its run: it waits
/// for its answer, or its command was granted and has started or can still
/// start, it has not run and been read back, and its task is still open.
///
/// A grant runs only in the session it was granted to (`LIVE_GRANT`), and a
/// card has one grant, so a grant left unspent when that session ends will
/// never run.
macro_rules! card_still_to_run {
    ($card:literal) => {
        concat!(
            "((",
            $card,
            ".state = 'pending' OR EXISTS(SELECT 1 FROM decision_command_grants held_grant
                 WHERE held_grant.decision_id = ",
            $card,
            ".id AND (held_grant.consumed_at IS NOT NULL
                   OR EXISTS(SELECT 1 FROM worker_sessions grant_session
                       WHERE grant_session.session_id = held_grant.session_id
                         AND grant_session.ended_at IS NULL)))) AND NOT ",
            $crate::release_card_holds::card_read_back!($card),
            " AND NOT EXISTS(SELECT 1 FROM tasks card_task WHERE card_task.id = ",
            $card,
            ".task_id AND (card_task.removed_at IS NOT NULL
                 OR card_task.state IN ('completed', 'abandoned'))))"
        )
    };
}

/// Whether the card hold aliased `$hold` still holds: its task waits for its
/// release and its card can still end it.
macro_rules! card_hold_stands {
    ($hold:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM tasks card_parked, decision_requests held_card
              WHERE card_parked.id = ",
            $hold,
            ".task_id AND card_parked.state = 'awaiting_release'
                AND card_parked.removed_at IS NULL AND held_card.id = ",
            $hold,
            ".decision_id AND ",
            $crate::release_card_holds::card_still_to_run!("held_card"),
            ")"
        )
    };
}

/// Whether the release of the task aliased `$task` waits for a card's run.
macro_rules! release_waits_for_a_card {
    ($task:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM release_card_holds standing_card_hold
              WHERE standing_card_hold.task_id = ",
            $task,
            ".id AND ",
            $crate::release_card_holds::card_hold_stands!("standing_card_hold"),
            ")"
        )
    };
}

pub(crate) use {card_hold_stands, card_read_back, card_still_to_run, release_waits_for_a_card};

/// One thing that three or more parked tasks of one repository wait for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CrowdedReleaseHold {
    /// The repository, by its folder's name.
    pub repository: String,
    /// What they wait for: a task or a card, with its title and full id.
    pub waits_for: String,
    /// How many parked tasks wait for it.
    pub tasks: i64,
    /// When the oldest of their holds was recorded, Unix seconds.
    pub oldest_hold_at: i64,
}

/// A card hold whose card has run, cannot run, or whose task closed, on a
/// parked task nothing else holds.
pub(crate) struct EndedCard {
    pub(crate) task: TaskId,
    pub(crate) id: String,
    pub(crate) title: String,
    /// What became of it.
    pub(crate) became: String,
    /// Whether what the release waited for came.
    pub(crate) arrived: bool,
}

impl TaskStore {
    /// Records that the release of `task`, in Awaiting release, waits for the
    /// command card `card` to run and be read back. A hold on the card's own
    /// task is replaced: the card is the step the release needed from it.
    /// Whether anything changed.
    ///
    /// # Errors
    /// Refuses anyone but Queen and the operator, a task that is not in
    /// Awaiting release, a card that names no command, is the task's own or
    /// can no longer run, its grant included, and an empty or oversized
    /// reason.
    pub fn hold_release_for_card(
        &self,
        task: TaskId,
        card: DecisionRequestId,
        reason: &str,
        actor: &TaskActivityActor,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let reason = checked_reason(reason)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        task_prerequisites::authorize(&transaction, actor)?;
        if task_prerequisites::local_task(&transaction, task)? != TaskState::AwaitingRelease {
            return Err(TaskPrerequisiteError::OnlyParkedWorkHoldsARelease.into());
        }
        let found: Option<(Option<String>, bool, bool)> = transaction
            .query_row(
                concat!(
                    "SELECT card.task_id, card.requested_command IS NOT NULL, ",
                    card_still_to_run!("card"),
                    " FROM decision_requests card WHERE card.id = ?1"
                ),
                [card.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((card_task, names_a_command, still_to_run)) = found else {
            return Err(TaskStoreError::InvalidTaskWait(format!(
                "No card {card} is recorded."
            )));
        };
        if !names_a_command {
            return Err(TaskStoreError::InvalidTaskWait(
                "That card asks no command, so no run of it can end the wait. Name the task \
                 instead, with swarm_set_task_prerequisite."
                    .to_owned(),
            ));
        }
        if card_task.as_deref() == Some(task.to_string().as_str()) {
            return Err(TaskStoreError::InvalidTaskWait(
                "That card is the parked task's own, so its release would wait for itself."
                    .to_owned(),
            ));
        }
        if !still_to_run {
            return Err(TaskStoreError::InvalidTaskWait(
                "That card has already run and been read back, or it can no longer run: \
                 withdrawn, answered without its command, its grant lapsed unrun with the \
                 session it was granted to, or its task is closed."
                    .to_owned(),
            ));
        }
        let known: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM release_card_holds
             WHERE task_id = ?1 AND decision_id = ?2 AND reason = ?3 AND ended_at IS NULL)",
            params![task.to_string(), card.to_string(), reason],
            |row| row.get(0),
        )?;
        if known {
            return Ok(false);
        }
        transaction.execute(
            "INSERT INTO release_card_holds
                 (task_id, decision_id, reason, actor_kind, actor_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(task_id, decision_id) DO UPDATE SET
                 reason = excluded.reason, actor_kind = excluded.actor_kind,
                 actor_id = excluded.actor_id, created_at = excluded.created_at,
                 ended_at = NULL",
            params![
                task.to_string(),
                card.to_string(),
                reason,
                actor.kind.to_string(),
                actor.id,
                now
            ],
        )?;
        let replaced = match &card_task {
            Some(card_task) => {
                transaction.execute(
                    "DELETE FROM release_holds WHERE task_id = ?1 AND needed_id = ?2",
                    params![task.to_string(), card_task],
                )? > 0
            }
            None => false,
        };
        let text = match (replaced, &card_task) {
            (true, Some(card_task)) => format!(
                "Its release waits for card {card} to run and be read back, not for all of \
                 {card_task}: {reason}"
            ),
            _ => format!("Its release waits for card {card} to run and be read back: {reason}"),
        };
        crate::release_holds::note(&transaction, task, &text, actor, now)?;
        transaction.commit()?;
        Ok(true)
    }

    /// Takes back a release's wait for the card `card`. Whether anything was
    /// recorded.
    ///
    /// # Errors
    /// Refuses anyone but Queen and the operator, and an invalid reason.
    pub fn let_release_go_for_card(
        &self,
        task: TaskId,
        card: DecisionRequestId,
        reason: &str,
        actor: &TaskActivityActor,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let reason = checked_reason(reason)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        task_prerequisites::authorize(&transaction, actor)?;
        let removed = transaction.execute(
            "DELETE FROM release_card_holds WHERE task_id = ?1 AND decision_id = ?2",
            params![task.to_string(), card.to_string()],
        )? > 0;
        if removed {
            crate::release_holds::note(
                &transaction,
                task,
                &format!("Its release no longer waits for card {card}. {reason}"),
                actor,
                now,
            )?;
        }
        transaction.commit()?;
        Ok(removed)
    }

    /// What three or more parked tasks of one repository wait for, the most
    /// held first.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn crowded_release_holds(&self) -> Result<Vec<CrowdedReleaseHold>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(concat!(
            "SELECT line, 'task', needed_id, needed_title, COUNT(DISTINCT parked_id), MIN(held_at)
             FROM (SELECT ",
            release_line!("parked.workspace"),
            " AS line, needed.id AS needed_id, needed.title AS needed_title,
                    parked.id AS parked_id, release_hold.created_at AS held_at
               FROM release_holds release_hold
               JOIN tasks parked ON parked.state = 'awaiting_release'
                AND parked.removed_at IS NULL AND ",
            release_hold_covers!("release_hold", "parked.id", "parked.workspace"),
            " JOIN tasks needed ON needed.id = release_hold.needed_id
               WHERE ",
            release_hold_stands!("release_hold"),
            ") GROUP BY line, needed_id HAVING COUNT(DISTINCT parked_id) >= ?1
             UNION ALL
             SELECT line, 'card', card_id, card_title, COUNT(DISTINCT parked_id), MIN(held_at)
             FROM (SELECT ",
            release_line!("parked.workspace"),
            " AS line, card.id AS card_id, card.title AS card_title,
                    parked.id AS parked_id, card_hold.created_at AS held_at
               FROM release_card_holds card_hold
               JOIN tasks parked ON parked.id = card_hold.task_id
               JOIN decision_requests card ON card.id = card_hold.decision_id
               WHERE ",
            card_hold_stands!("card_hold"),
            ") GROUP BY line, card_id HAVING COUNT(DISTINCT parked_id) >= ?1
             ORDER BY 5 DESC, 6, 3"
        ))?;
        let crowded = statement
            .query_map([CROWDED_HOLD_TASKS], |row| {
                let (line, kind, id, title): (String, String, String, String) =
                    (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
                Ok(CrowdedReleaseHold {
                    repository: repository_label(&line),
                    waits_for: format!("{kind} \"{}\" ({id})", excerpt(&title, MAX_QUOTED_CHARS)),
                    tasks: row.get(4)?,
                    oldest_hold_at: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(crowded)
    }
}

fn checked_reason(reason: &str) -> Result<&str, TaskStoreError> {
    let reason = reason.trim();
    if reason.is_empty() || reason.len() > MAX_RELEASE_DATE_REASON_BYTES {
        return Err(TaskStoreError::InvalidTaskWait(format!(
            "Say what the release needs from the card in 1 to {MAX_RELEASE_DATE_REASON_BYTES} \
             bytes."
        )));
    }
    Ok(reason)
}

/// Each parked task whose release waits for a card's run, then the card's
/// task, oldest hold first, so the card's task is ranked by what it holds up.
pub(crate) fn held_for_cards(
    connection: &Connection,
) -> Result<Vec<(TaskId, TaskId)>, TaskStoreError> {
    connection
        .prepare(concat!(
            "SELECT card_hold.task_id, card.task_id FROM release_card_holds card_hold
             JOIN decision_requests card ON card.id = card_hold.decision_id
             WHERE card.task_id IS NOT NULL AND ",
            card_hold_stands!("card_hold"),
            " ORDER BY card_hold.created_at, card_hold.decision_id, card_hold.task_id"
        ))?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|(parked, needed)| Ok((parse_task_id(&parked)?, parse_task_id(&needed)?)))
        .collect()
}

/// The cards the releases in the folder `workspace` wait for, as the
/// operator's release card says them.
pub(crate) fn cards_releases_wait_for(
    connection: &Connection,
    workspace: &str,
) -> Result<Vec<String>, TaskStoreError> {
    Ok(connection
        .prepare(concat!(
            "SELECT DISTINCT card.title, card.id,
                    CASE WHEN card.state = 'pending' THEN 'waiting for its answer'
                         WHEN card_grant.consumed_at IS NULL THEN 'granted, not yet run'
                         WHEN card_grant.run_settled_at IS NULL THEN 'may still be running'
                         ELSE 'ran, not yet read back' END
             FROM tasks parked JOIN release_card_holds card_hold ON card_hold.task_id = parked.id
             JOIN decision_requests card ON card.id = card_hold.decision_id
             LEFT JOIN decision_command_grants card_grant ON card_grant.decision_id = card.id
             WHERE parked.workspace = ?1 AND ",
            card_hold_stands!("card_hold"),
            " ORDER BY card.id"
        ))?
        .query_map([workspace], |row| {
            let (title, id, state): (String, String, String) =
                (row.get(0)?, row.get(1)?, row.get(2)?);
            Ok(format!(
                "card \"{}\" ({id}): {state}",
                excerpt(&title, MAX_QUOTED_CHARS)
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?)
}

/// The card holds that ended and whose releaser was not told, on parked
/// tasks nothing else holds, with what became of each card.
pub(crate) fn ended_card_holds(connection: &Connection) -> Result<Vec<EndedCard>, TaskStoreError> {
    let mut statement = connection.prepare(concat!(
        "SELECT parked.id, card.id, card.title, card.state, card.resolution_action,
                card_task.state, card_task.removed_at IS NOT NULL,
                (SELECT read_back.note FROM task_activity read_back
                  WHERE read_back.task_id = card_grant.task_id AND read_back.actor_kind = 'worker'
                    AND read_back.actor_id = card_grant.worker_id
                    AND read_back.kind IN ('state_changed', 'noted')
                    AND read_back.occurred_at > card_grant.consumed_at
                  ORDER BY read_back.sequence LIMIT 1),
                ran_by.name, ",
        card_read_back!("card"),
        ", card_grant.decision_id IS NOT NULL AND card_grant.consumed_at IS NULL",
        " FROM release_card_holds card_hold
         JOIN tasks parked ON parked.id = card_hold.task_id
         JOIN decision_requests card ON card.id = card_hold.decision_id
         LEFT JOIN decision_command_grants card_grant ON card_grant.decision_id = card.id
         LEFT JOIN worker_profiles ran_by ON ran_by.id = card_grant.worker_id
         LEFT JOIN tasks card_task ON card_task.id = card.task_id
         WHERE card_hold.ended_at IS NULL
           AND parked.state = 'awaiting_release' AND parked.removed_at IS NULL
           AND NOT ",
        crate::release_holds::release_is_held!("parked"),
        " ORDER BY parked.id, card_hold.created_at, card.id"
    ))?;
    let rows = statement
        .query_map([], |row| {
            Ok(EndedCardRow {
                parked: row.get(0)?,
                id: row.get(1)?,
                title: row.get(2)?,
                state: row.get(3)?,
                answer: row.get(4)?,
                task_state: row.get(5)?,
                removed: row.get(6)?,
                read_back: row.get(7)?,
                ran_by: row.get(8)?,
                done: row.get(9)?,
                lapsed: row.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|row| {
            let (became, arrived) = row.became();
            Ok(EndedCard {
                task: parse_task_id(&row.parked)?,
                id: row.id,
                title: row.title,
                became,
                arrived,
            })
        })
        .collect()
}

/// One ended card hold as the store reads it.
struct EndedCardRow {
    parked: String,
    id: String,
    title: String,
    /// The card's state.
    state: String,
    /// The answer it was given, if any.
    answer: Option<String>,
    /// Its task's state and whether that task was removed, if it has one.
    task_state: Option<String>,
    removed: Option<bool>,
    /// The worker's first note or move after its run started.
    read_back: Option<String>,
    ran_by: Option<String>,
    /// Whether it ran and was read back.
    done: bool,
    /// Whether its grant was left unspent.
    lapsed: bool,
}

impl EndedCardRow {
    /// What became of the card, and whether what the release waited for
    /// came.
    fn became(&self) -> (String, bool) {
        if self.done {
            let line = self
                .read_back
                .as_deref()
                .and_then(|note| note.lines().next());
            (
                format!(
                    "ran, and {} read it back: \"{}\"",
                    self.ran_by.as_deref().unwrap_or("the worker that ran it"),
                    excerpt(line.unwrap_or_default(), MAX_QUOTED_CHARS)
                ),
                true,
            )
        } else if self.removed == Some(true) {
            (
                "did not run, and its task was removed from the board".to_owned(),
                false,
            )
        } else if self.task_state.as_deref() == Some("abandoned") {
            ("did not run, and its task was abandoned".to_owned(), false)
        } else if self.task_state.as_deref() == Some("completed") {
            (
                "did not run here, and its task is completed".to_owned(),
                true,
            )
        } else if self.state == "withdrawn" {
            ("was withdrawn without running".to_owned(), false)
        } else if self.lapsed {
            (
                "was granted, and the grant lapsed unrun when the session it was granted to \
                 ended"
                    .to_owned(),
                false,
            )
        } else {
            (
                format!(
                    "was answered \"{}\", which does not run its command",
                    excerpt(self.answer.as_deref().unwrap_or_default(), MAX_QUOTED_CHARS)
                ),
                false,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{DecisionRequestKind, DecisionUrgency, WorkerId, WorkerSessionId};

    use super::*;
    use crate::release_waits::tests::{
        Hive, MERGED, PARKED, WORKSPACE, another_worker, hive, park, swarm_messages,
    };
    use crate::{GRANT_COMMAND_ACTION, NewDecisionRequest, ReleaseHold};

    /// Long past an unmeasured repository's threshold (ADR 0180).
    const LATE: i64 = MERGED + 3 * 24 * 60 * 60;
    const RELEASE: &str = "bash scripts/release.sh --sha 5c45d04c";

    fn operator() -> TaskActivityActor {
        TaskActivityActor::operator()
    }

    /// An upgrade in progress by a second worker, a card of it that releases
    /// a migration, and merged work parked behind the upgrade.
    struct Plan {
        hive: Hive,
        /// The worker running the upgrade, and its session.
        upgrader: WorkerId,
        upgrader_session: WorkerSessionId,
        upgrade: TaskId,
        swap: TaskId,
        card: DecisionRequestId,
    }

    fn plan() -> Plan {
        let hive = hive();
        let (upgrader, session) = another_worker(&hive, "Petal 2", WORKSPACE);
        let upgrade = hive
            .store
            .create_task("Upgrade the database", WORKSPACE)
            .unwrap()
            .id;
        hive.store
            .transition_task(upgrade, TaskState::Ready)
            .unwrap();
        hive.store.assign_task(upgrade, session).unwrap();
        hive.store
            .transition_task(upgrade, TaskState::Active)
            .unwrap();
        let swap = park(&hive, "The swap", PARKED);
        let card = hive
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: upgrader,
                task_id: Some(upgrade),
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Release the migration",
                summary: "One release before the upgrade.",
                reason: "It writes production.",
                risk: "",
                evidence: "",
                suggested_action: "",
                allowed_actions: &[],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: Some(RELEASE),
                requested_script: None,
            })
            .unwrap()
            .id;
        Plan {
            hive,
            upgrader,
            upgrader_session: session,
            upgrade,
            swap,
            card,
        }
    }

    impl Plan {
        fn hold_on_card(&self, task: TaskId) -> Result<bool, TaskStoreError> {
            self.hive.store.hold_release_for_card(
                task,
                self.card,
                "the migration ships with it",
                &operator(),
                PARKED + 60,
            )
        }

        /// The card granted, and spent a minute ago as its command started.
        fn run(&self) {
            self.hive
                .store
                .resolve_decision_request(self.card, GRANT_COMMAND_ACTION, "", "inbox")
                .unwrap();
            let grant = self
                .hive
                .store
                .live_command_grant(self.upgrader, RELEASE)
                .unwrap()
                .unwrap();
            assert!(self.hive.store.spend_command_grant(&grant.source).unwrap());
            self.hive
                .store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE decision_command_grants SET consumed_at = consumed_at - 60
                     WHERE decision_id = ?1",
                    [self.card.to_string()],
                )
                .unwrap();
        }

        fn seen_over(&self) {
            let started: i64 = self
                .hive
                .store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT consumed_at FROM decision_command_grants WHERE decision_id = ?1",
                    [self.card.to_string()],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(
                self.hive
                    .store
                    .settle_command_run(self.card, started + 5)
                    .unwrap()
            );
        }

        fn read_back(&self, note: &str) {
            self.hive
                .store
                .record_task_note(self.upgrade, self.upgrader, note)
                .unwrap();
        }

        fn ended(&self, now: i64) -> usize {
            self.hive.store.end_release_holds(now).unwrap().ended
        }
    }

    /// ADR 0296: the release waits for the card, not for the upgrade it is a
    /// step of. It ends once the card has run and its worker read it back,
    /// while the upgrade is still Active, and the notice quotes the read-back.
    #[test]
    fn a_hold_on_a_card_ends_when_its_run_is_read_back_not_when_its_task_completes() {
        let up = plan();
        up.hive
            .store
            .hold_release(
                up.swap,
                &ReleaseHold {
                    needed: up.upgrade,
                    whole_release: false,
                    reason: "main carries the migration",
                },
                &operator(),
                PARKED + 30,
            )
            .unwrap();
        assert!(up.hold_on_card(up.swap).unwrap());
        let task_holds: i64 = up
            .hive
            .store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM release_holds", [], |row| row.get(0))
            .unwrap();
        assert_eq!(task_holds, 0, "the card replaces the hold on its own task");
        assert_eq!(
            crate::release_holds::held_releases(&up.hive.store.connection().unwrap()).unwrap(),
            [(up.swap, up.upgrade)],
            "the upgrade is ranked by the release its card holds up"
        );
        assert!(
            !up.hold_on_card(up.swap).unwrap(),
            "the same hold again changes nothing"
        );

        assert_eq!(up.ended(LATE), 0, "the card waits for its answer");
        let card_line =
            |state: &str| format!("card \"Release the migration\" ({}): {state}", up.card);
        let release_card_says = || {
            crate::release_holds::what_releases_wait_for(
                &up.hive.store.connection().unwrap(),
                WORKSPACE,
                LATE,
            )
            .unwrap()
        };
        assert!(
            release_card_says().contains(&card_line("waiting for its answer")),
            "{:?}",
            release_card_says()
        );
        up.run();
        assert!(
            release_card_says().contains(&card_line("may still be running")),
            "{:?}",
            release_card_says()
        );
        assert_eq!(up.ended(LATE + 60), 0, "it may still be running");
        up.seen_over();
        assert_eq!(up.ended(LATE + 120), 0, "it ran, and nobody read it back");
        up.read_back("RELEASED. The migration is live on production, read back at 05:20Z.\nMore.");
        assert_eq!(up.ended(LATE + 180), 1);
        assert_eq!(
            up.hive.store.get_task(up.upgrade).unwrap().state,
            TaskState::Active,
            "the upgrade itself is still under way"
        );
        let told = swarm_messages(&up.hive, up.swap);
        let body = &told.last().unwrap().body;
        assert!(
            body.contains(&format!(
                "card \"Release the migration\" ({}) ran, and Petal 2 read it back: \"RELEASED. \
                 The migration is live on production, read back at 05:20Z.\"",
                up.card
            )),
            "{body}"
        );
        assert!(body.contains("Nothing recorded holds it now."), "{body}");
        assert_eq!(up.ended(LATE + 240), 0, "told once");
    }

    /// A note written while the run may still be going reads back nothing:
    /// the hold waits until Swarm sees the run over.
    #[test]
    fn a_card_still_running_holds_the_release_whatever_its_worker_writes() {
        let up = plan();
        assert!(up.hold_on_card(up.swap).unwrap());
        up.run();
        up.read_back("Running the release now.");
        assert_eq!(up.ended(LATE), 0, "Swarm has not seen the run end");
        up.seen_over();
        assert_eq!(up.ended(LATE + 60), 1);
    }

    /// A card that will not run ends the hold, and the notice sends whoever
    /// releases the work to Queen, as abandoned work does.
    #[test]
    fn a_card_withdrawn_unrun_ends_the_hold_and_sends_the_releaser_to_queen() {
        let up = plan();
        assert!(up.hold_on_card(up.swap).unwrap());
        up.hive
            .store
            .withdraw_decision_request(up.card, up.upgrader, "Filed again with the new SHA.")
            .unwrap();
        assert_eq!(up.ended(LATE), 1);
        let told = swarm_messages(&up.hive, up.swap);
        let body = &told.last().unwrap().body;
        assert!(body.contains("was withdrawn without running."), "{body}");
        assert!(
            body.contains("What the release needed from it will not come that way."),
            "{body}"
        );
    }

    /// A grant runs only in the session it was granted to. Left unspent when
    /// that session ends, it never runs, so the hold ends as not arrived and
    /// the releaser is told why. A grant whose run started is not lapsed.
    #[test]
    fn a_grant_left_unrun_when_its_session_ends_ends_the_hold_and_says_why() {
        let up = plan();
        assert!(up.hold_on_card(up.swap).unwrap());
        up.hive
            .store
            .resolve_decision_request(up.card, GRANT_COMMAND_ACTION, "", "inbox")
            .unwrap();
        assert_eq!(
            up.ended(LATE),
            0,
            "granted, and its session can still run it"
        );
        up.hive
            .store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = unixepoch() WHERE session_id = ?1",
                [up.upgrader_session.to_string()],
            )
            .unwrap();
        assert!(
            up.hive
                .store
                .live_command_grant(up.upgrader, RELEASE)
                .unwrap()
                .is_none(),
            "the grant can no longer be spent"
        );
        assert_eq!(up.ended(LATE + 60), 1);
        let told = swarm_messages(&up.hive, up.swap);
        let body = &told.last().unwrap().body;
        assert!(
            body.contains(&format!(
                "card \"Release the migration\" ({}) was granted, and the grant lapsed unrun \
                 when the session it was granted to ended.",
                up.card
            )),
            "{body}"
        );
        assert!(
            body.contains("What the release needed from it will not come that way."),
            "{body}"
        );
        let fonts = park(&up.hive, "The fonts", PARKED);
        let refused = up.hold_on_card(fonts).unwrap_err().to_string();
        assert!(refused.contains("its grant lapsed unrun"), "{refused}");
    }

    /// A run that started before its session ended is not lapsed: it still
    /// waits to be read back.
    #[test]
    fn a_run_started_before_its_session_ended_still_holds_until_read_back() {
        let up = plan();
        assert!(up.hold_on_card(up.swap).unwrap());
        up.run();
        up.hive
            .store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = unixepoch() WHERE session_id = ?1",
                [up.upgrader_session.to_string()],
            )
            .unwrap();
        assert_eq!(up.ended(LATE), 0, "it may have run, so nothing is told yet");
        assert_eq!(
            up.hive
                .store
                .settle_command_runs_of_ended_sessions()
                .unwrap(),
            1
        );
        assert_eq!(up.ended(LATE + 60), 0, "seen over, and nobody read it back");
        up.read_back("Ran before the restart; the migration is live.");
        assert_eq!(up.ended(LATE + 120), 1);
    }

    /// Only Queen or the operator holds a release, only parked work is held,
    /// and only a command card that can still run holds it.
    #[test]
    fn only_a_command_card_that_can_still_run_holds_parked_work() {
        let up = plan();
        let by_worker = up.hive.store.hold_release_for_card(
            up.swap,
            up.card,
            "the migration",
            &TaskActivityActor::worker(up.hive.worker),
            PARKED,
        );
        assert!(by_worker.is_err(), "a worker holds no release");
        let own = up
            .hive
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: up.hive.worker,
                task_id: Some(up.swap),
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Release the swap",
                summary: "Its own release.",
                reason: "It writes production.",
                risk: "",
                evidence: "",
                suggested_action: "",
                allowed_actions: &[],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: Some(RELEASE),
                requested_script: None,
            })
            .unwrap()
            .id;
        let itself = up
            .hive
            .store
            .hold_release_for_card(up.swap, own, "itself", &operator(), PARKED)
            .unwrap_err()
            .to_string();
        assert!(itself.contains("wait for itself"), "{itself}");
        let open = up.hold_on_card(up.upgrade).unwrap_err();
        assert!(
            matches!(
                open,
                TaskStoreError::TaskPrerequisite(
                    TaskPrerequisiteError::OnlyParkedWorkHoldsARelease
                )
            ),
            "{open:?}"
        );
        assert!(
            up.hive
                .store
                .let_release_go_for_card(up.swap, up.card, "Not needed.", &operator(), PARKED)
                .is_ok_and(|removed| !removed),
            "nothing to take back"
        );
        assert!(up.hold_on_card(up.swap).unwrap());
        assert!(
            up.hive
                .store
                .let_release_go_for_card(up.swap, up.card, "Not needed.", &operator(), PARKED)
                .unwrap()
        );
        up.hive
            .store
            .withdraw_decision_request(up.card, up.upgrader, "Not needed.")
            .unwrap();
        let withdrawn = up.hold_on_card(up.swap).unwrap_err().to_string();
        assert!(withdrawn.contains("can no longer run"), "{withdrawn}");
    }

    /// ADR 0296: one or two tasks shipping after another is what a hold is
    /// for; at three, Queen is shown what they wait for and since when.
    #[test]
    fn three_parked_tasks_waiting_for_one_thing_are_shown_with_the_oldest_hold() {
        let up = plan();
        let strings = park(&up.hive, "The strings", PARKED);
        assert!(up.hold_on_card(up.swap).unwrap());
        assert!(up.hold_on_card(strings).unwrap());
        assert!(up.hive.store.crowded_release_holds().unwrap().is_empty());
        let third = park(&up.hive, "The fonts", PARKED);
        up.hive
            .store
            .hold_release_for_card(third, up.card, "the migration", &operator(), PARKED + 600)
            .unwrap();
        let crowded = up.hive.store.crowded_release_holds().unwrap();
        assert_eq!(
            crowded,
            [CrowdedReleaseHold {
                repository: "petal".to_owned(),
                waits_for: format!("card \"Release the migration\" ({})", up.card),
                tasks: 3,
                oldest_hold_at: PARKED + 60,
            }]
        );
    }
}
