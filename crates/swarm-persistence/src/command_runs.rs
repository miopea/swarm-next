//! When a command card's run started, and when Swarm saw it over (ADR 0289).
//!
//! A grant is spent as its command starts (ADR 0129), so `consumed_at` is the
//! run's start. A Bash call can be moved to the background and return while
//! its command still runs, so the end of a call is the end of the run only
//! when the call came back in the foreground. The worker's grant mod tells
//! Swarm when it did (ADR 0294). Otherwise a run counts as over once Swarm
//! sees its worker resting with nothing in the background after the run
//! started, or once the session it ran in has ended. `run_settled_at` is when
//! Swarm heard or saw that, which is never before the command finished.
//!
//! Workers sharing a repository read these before they run a card of their
//! own, so none of them waits for another's reply to learn that nothing of
//! theirs is running.

use std::str::FromStr;

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::{DecisionRequestId, TaskId, WorkerId, WorkerSessionId};

use crate::{TaskStore, TaskStoreError};

/// How far back a run is watched and listed. A card's run still going a day
/// after it started is past what Swarm watches, and the listing says so.
pub const COMMAND_RUN_WINDOW_SECONDS: i64 = 24 * 60 * 60;

/// The most runs one listing returns, newest first.
const MAX_LISTED_RUNS: i64 = 50;

pub(crate) fn migrate_command_runs(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    // NULL on every grant spent before this step: nothing was watching their
    // ends. The ones inside the window are settled by the first passes that
    // see their workers rest, and the older ones are never listed.
    crate::add_column_once(
        transaction,
        "decision_command_grants",
        "run_settled_at",
        "INTEGER",
        version,
    )?;
    transaction.execute_batch(
        "CREATE INDEX IF NOT EXISTS decision_command_grants_open_runs
             ON decision_command_grants(consumed_at)
             WHERE consumed_at IS NOT NULL AND run_settled_at IS NULL;",
    )
}

/// A run Swarm has not yet seen end, and the session it runs in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenCommandRun {
    pub decision_id: DecisionRequestId,
    pub session_id: WorkerSessionId,
    pub started_at: i64,
}

/// A card's run in a repository, as a worker about to run one there reads it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandRun {
    pub decision_id: DecisionRequestId,
    pub task_id: TaskId,
    pub task_title: String,
    pub worker_id: WorkerId,
    pub worker_name: String,
    pub started_at: i64,
    /// When Swarm saw it over; `None` while it may still be running.
    pub seen_over_at: Option<i64>,
}

impl TaskStore {
    /// The runs started in the window before `now` that Swarm has not seen
    /// end, oldest first.
    ///
    /// # Errors
    /// Returns an error when the grants cannot be read.
    pub fn open_command_runs(&self, now: i64) -> Result<Vec<OpenCommandRun>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT decision_id, session_id, consumed_at FROM decision_command_grants
             WHERE consumed_at IS NOT NULL AND run_settled_at IS NULL
               AND session_id IS NOT NULL AND consumed_at >= ?1
             ORDER BY consumed_at, decision_id",
        )?;
        let runs = statement
            .query_map([now - COMMAND_RUN_WINDOW_SECONDS], |row| {
                Ok(OpenCommandRun {
                    decision_id: parse_id(&row.get::<_, String>(0)?)?,
                    session_id: parse_id(&row.get::<_, String>(1)?)?,
                    started_at: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(runs)
    }

    /// Records that Swarm saw this run over at `seen_at`: its worker was
    /// resting with nothing in the background. Only a run still open, and
    /// only one that started before `seen_at`, since a look taken before the
    /// command started says nothing about it.
    ///
    /// # Errors
    /// Returns an error when the update fails.
    pub fn settle_command_run(
        &self,
        decision_id: DecisionRequestId,
        seen_at: i64,
    ) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        let settled = connection.execute(
            "UPDATE decision_command_grants SET run_settled_at = ?2
             WHERE decision_id = ?1 AND run_settled_at IS NULL
               AND consumed_at IS NOT NULL AND consumed_at < ?2",
            params![decision_id.to_string(), seen_at],
        )?;
        Ok(settled == 1)
    }

    /// Records that `worker`'s own run of this card is over at `seen_at`: its
    /// grant mod saw the command's call come back in the foreground
    /// (ADR 0294). Only that worker's run, only one still open, and never
    /// before it started.
    ///
    /// # Errors
    /// Returns an error when the update fails.
    pub fn settle_own_command_run(
        &self,
        worker: WorkerId,
        decision_id: DecisionRequestId,
        seen_at: i64,
    ) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        let settled = connection.execute(
            "UPDATE decision_command_grants SET run_settled_at = ?3
             WHERE decision_id = ?1 AND worker_id = ?2 AND run_settled_at IS NULL
               AND consumed_at IS NOT NULL AND consumed_at <= ?3",
            params![decision_id.to_string(), worker.to_string(), seen_at],
        )?;
        Ok(settled == 1)
    }

    /// Settles every open run whose session has ended, at the moment it ended:
    /// a stopped session runs nothing of its worker's.
    ///
    /// # Errors
    /// Returns an error when the update fails.
    pub fn settle_command_runs_of_ended_sessions(&self) -> Result<usize, TaskStoreError> {
        let connection = self.connection()?;
        Ok(connection.execute(
            "UPDATE decision_command_grants
             SET run_settled_at = MAX(consumed_at, (
                 SELECT s.ended_at FROM worker_sessions s
                 WHERE s.session_id = decision_command_grants.session_id))
             WHERE run_settled_at IS NULL AND consumed_at IS NOT NULL
               AND EXISTS (SELECT 1 FROM worker_sessions s
                           WHERE s.session_id = decision_command_grants.session_id
                             AND s.ended_at IS NOT NULL)",
            [],
        )?)
    }

    /// The card runs started in the window before `now` by any worker of
    /// `worker`'s repository, `worker`'s own included, newest first. `None`
    /// when Swarm knows no repository for `worker`.
    ///
    /// # Errors
    /// Returns an error when the runs cannot be read.
    pub fn repository_command_runs(
        &self,
        worker: WorkerId,
        now: i64,
    ) -> Result<Option<Vec<CommandRun>>, TaskStoreError> {
        let connection = self.connection()?;
        let repository: Option<String> = connection
            .query_row(
                "SELECT repository FROM worker_profiles WHERE id = ?1",
                [worker.to_string()],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        let Some(repository) = repository else {
            return Ok(None);
        };
        let mut statement = connection.prepare(
            "SELECT g.decision_id, g.task_id, t.title, g.worker_id, w.name,
                    g.consumed_at, g.run_settled_at
             FROM decision_command_grants g
             JOIN worker_profiles w ON w.id = g.worker_id
             JOIN tasks t ON t.id = g.task_id
             WHERE w.repository = ?1 AND g.consumed_at IS NOT NULL AND g.consumed_at >= ?2
             ORDER BY g.consumed_at DESC, g.decision_id
             LIMIT ?3",
        )?;
        let runs = statement
            .query_map(
                params![
                    repository,
                    now - COMMAND_RUN_WINDOW_SECONDS,
                    MAX_LISTED_RUNS
                ],
                |row| {
                    Ok(CommandRun {
                        decision_id: parse_id(&row.get::<_, String>(0)?)?,
                        task_id: parse_id(&row.get::<_, String>(1)?)?,
                        task_title: row.get(2)?,
                        worker_id: parse_id(&row.get::<_, String>(3)?)?,
                        worker_name: row.get(4)?,
                        started_at: row.get(5)?,
                        seen_over_at: row.get(6)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some(runs))
    }
}

fn parse_id<T: FromStr>(value: &str) -> rusqlite::Result<T> {
    T::from_str(value).map_err(|_| rusqlite::Error::InvalidQuery)
}

#[cfg(test)]
mod tests {
    use swarm_domain::{DecisionRequestKind, DecisionUrgency, ProviderKind};

    use super::*;
    use crate::{CommandGrantSource, GRANT_COMMAND_ACTION, NewDecisionRequest};

    const REPOSITORY: &str = "/projects/petal/.git";
    const WRITE: &str = "bash /scratch/write-rows.sh";

    struct Petal {
        store: TaskStore,
        writer: WorkerId,
        writer_session: WorkerSessionId,
        peer: WorkerId,
        task: TaskId,
    }

    /// Two workers of one repository, each running, and a task to card.
    fn petal() -> Petal {
        let store = TaskStore::in_memory().unwrap();
        let mut workers = Vec::new();
        for (name, position) in [("Petal", 1), ("Petal 2", 2)] {
            let worker = store
                .create_worker(
                    name,
                    ProviderKind::ClaudeCode,
                    "/projects/petal",
                    false,
                    position,
                )
                .unwrap();
            store
                .set_worker_repository(worker.id, Some(REPOSITORY))
                .unwrap();
            let session = WorkerSessionId::new();
            store.bind_worker_session(worker.id, session).unwrap();
            workers.push((worker.id, session));
        }
        let task = store
            .create_task("Write the rows", "/projects/petal")
            .unwrap();
        store.assign_task(task.id, workers[0].1).unwrap();
        Petal {
            store,
            writer: workers[0].0,
            writer_session: workers[0].1,
            peer: workers[1].0,
            task: task.id,
        }
    }

    /// The writer's card for `WRITE`, granted and then spent as its command
    /// starts, as the permission hook spends it.
    fn run_card(petal: &Petal) -> DecisionRequestId {
        let card = petal
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: petal.writer,
                task_id: Some(petal.task),
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Write the rows once",
                summary: "One guarded write.",
                reason: "Auto mode refused it.",
                risk: "",
                evidence: "",
                suggested_action: "",
                allowed_actions: &[],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: Some(WRITE),
                requested_script: None,
            })
            .unwrap();
        petal
            .store
            .resolve_decision_request(card.id, GRANT_COMMAND_ACTION, "", "inbox")
            .unwrap();
        let grant = petal
            .store
            .live_command_grant(petal.writer, WRITE)
            .unwrap()
            .unwrap();
        assert_eq!(grant.source, CommandGrantSource::Card(card.id));
        assert!(petal.store.spend_command_grant(&grant.source).unwrap());
        card.id
    }

    /// ADR 0289: a spent grant is a run, open until Swarm sees its worker
    /// rest after it started. Every worker of the repository sees it, and
    /// nobody outside it does.
    #[test]
    fn a_card_run_stays_open_until_swarm_sees_its_worker_rest_after_it_started() {
        let petal = petal();
        let now = || {
            i64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs(),
            )
            .unwrap()
        };
        assert!(petal.store.open_command_runs(now()).unwrap().is_empty());
        let card = run_card(&petal);

        let open = petal.store.open_command_runs(now()).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].decision_id, card);
        assert_eq!(open[0].session_id, petal.writer_session);
        let started = open[0].started_at;
        let seen = petal
            .store
            .repository_command_runs(petal.peer, now())
            .unwrap()
            .expect("the peer has a repository");
        assert_eq!(seen.len(), 1, "the peer sees the writer's run");
        assert_eq!(seen[0].worker_id, petal.writer);
        assert_eq!(seen[0].task_id, petal.task);
        assert_eq!(seen[0].task_title, "Write the rows");
        assert_eq!(seen[0].seen_over_at, None, "nothing has seen it end");

        let elsewhere = petal
            .store
            .create_worker(
                "Orchard",
                ProviderKind::ClaudeCode,
                "/projects/orchard",
                false,
                3,
            )
            .unwrap();
        assert_eq!(
            petal
                .store
                .repository_command_runs(elsewhere.id, now())
                .unwrap(),
            None,
            "a worker with no repository known is told so, not shown an empty list"
        );
        petal
            .store
            .set_worker_repository(elsewhere.id, Some("/projects/orchard/.git"))
            .unwrap();
        assert_eq!(
            petal
                .store
                .repository_command_runs(elsewhere.id, now())
                .unwrap(),
            Some(Vec::new()),
            "another repository's runs are not listed"
        );

        assert!(
            !petal.store.settle_command_run(card, started).unwrap(),
            "a look from the second the run started says nothing about it"
        );
        assert!(petal.store.settle_command_run(card, started + 5).unwrap());
        assert!(
            !petal.store.settle_command_run(card, started + 60).unwrap(),
            "the first time Swarm saw it over stands"
        );
        assert!(petal.store.open_command_runs(now()).unwrap().is_empty());
        let seen = petal
            .store
            .repository_command_runs(petal.peer, now())
            .unwrap()
            .unwrap();
        assert_eq!(seen[0].seen_over_at, Some(started + 5));

        assert_eq!(
            petal
                .store
                .repository_command_runs(petal.peer, started + COMMAND_RUN_WINDOW_SECONDS + 1)
                .unwrap(),
            Some(Vec::new()),
            "a run older than the window is not listed"
        );
    }

    /// ADR 0289: a stopped session runs nothing, so its runs end with it.
    #[test]
    fn a_card_run_ends_with_the_session_it_ran_in() {
        let petal = petal();
        let card = run_card(&petal);
        assert_eq!(
            petal.store.settle_command_runs_of_ended_sessions().unwrap(),
            0,
            "the session is still running"
        );
        petal
            .store
            .release_worker_session(petal.writer_session)
            .unwrap();
        assert_eq!(
            petal.store.settle_command_runs_of_ended_sessions().unwrap(),
            1
        );
        let runs = petal
            .store
            .repository_command_runs(petal.peer, run_started(&petal, card))
            .unwrap()
            .unwrap();
        assert_eq!(runs.len(), 1);
        assert!(
            runs[0]
                .seen_over_at
                .is_some_and(|over| over >= runs[0].started_at)
        );
    }

    /// ADR 0294: a run is over when its own worker's grant mod says its call
    /// came back in the foreground, while that worker is still busy. Nobody
    /// else can end it, nor end it before it started.
    #[test]
    fn a_card_run_is_over_when_its_worker_says_its_command_came_back() {
        let petal = petal();
        let card = run_card(&petal);
        let started = run_started(&petal, card);
        assert!(
            !petal
                .store
                .settle_own_command_run(petal.peer, card, started + 5)
                .unwrap(),
            "another worker of the repository cannot end it"
        );
        assert!(
            !petal
                .store
                .settle_own_command_run(petal.writer, card, started - 1)
                .unwrap(),
            "nor can a moment before it started"
        );
        assert!(
            petal
                .store
                .settle_own_command_run(petal.writer, card, started)
                .unwrap(),
            "a command that came back within the second it started is over"
        );
        assert!(
            !petal
                .store
                .settle_own_command_run(petal.writer, card, started + 9)
                .unwrap(),
            "once"
        );
        let runs = petal
            .store
            .repository_command_runs(petal.peer, started)
            .unwrap()
            .unwrap();
        assert_eq!(runs[0].seen_over_at, Some(started));
        assert!(petal.store.open_command_runs(started).unwrap().is_empty());
    }

    fn run_started(petal: &Petal, card: DecisionRequestId) -> i64 {
        let connection = petal.store.connection().unwrap();
        connection
            .query_row(
                "SELECT consumed_at FROM decision_command_grants WHERE decision_id = ?1",
                [card.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }
}
