//! Giving a due check to a worker to read (ADR 0324).
//!
//! A check is no task, so nothing briefs it. Each delivery pass gives the due
//! ones out beside the shared work: to a free worker of the repository, after
//! work somebody put first or that is urgent, and before ordinary Ready work,
//! as a due Check was ranked (ADR 0291). It arrives as a message from Swarm on
//! the finished task. While a worker has one it is given nothing else, and it
//! has one at a time.
//!
//! A check never disappears by going unanswered. One whose message did not
//! arrive, or that a worker left, is given out again, and after three workers
//! left it or did not wake for it, it becomes one task.

use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::{CheckId, ControlRoomEventKind, TaskCheck, TaskId, WorkerId, WorkerSessionId};

use crate::{
    MessageEnd, TaskStore, TaskStoreError,
    check_results::{read_check, turn_into_task},
    insert_control_room_event,
    ready_routing::home_repository,
    shared_tasks::{FreeWorker, parse_worker_id, sharer},
    task_checks::clip,
    worker_sleeps::not_put_to_sleep,
};

/// How long a message may wait for a running worker's prompt before its check
/// is given to whoever is free instead.
const ARRIVES_WITHIN: i64 = 30 * 60;
/// The same for a worker its message has to wake first.
const WAKES_WITHIN: i64 = 2 * 60 * 60;
/// How long a worker that has a check may rest without answering it. A worker
/// rests between the calls of a slow read.
const RESTS_WITHIN: i64 = 10 * 60;
/// The longest one worker has a check. The slowest read of 362 took 68
/// minutes, and nine in ten took under four.
const ANSWERS_WITHIN: i64 = 2 * 60 * 60;
/// How many workers may leave a check before it becomes a task.
const LEFT_BEFORE_A_TASK: i64 = 3;
/// Due checks one pass looks at.
const MAX_DUE_PER_PASS: usize = 64;

/// How a hand-out ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HandOutEnd {
    Answered,
    /// It reached the worker, who left it.
    Unanswered,
    /// It never reached the worker.
    Withdrawn,
}

impl HandOutEnd {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::Unanswered => "unanswered",
            Self::Withdrawn => "withdrawn",
        }
    }
}

/// Whether the worker aliased `$worker` has a check it has not answered.
macro_rules! has_a_check {
    ($worker:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM check_hand_outs in_hand
                 WHERE in_hand.worker_id = ",
            $worker,
            " AND in_hand.ended_at IS NULL)"
        )
    };
}
pub(crate) use has_a_check;

/// Ends the open hand-out of a check, if it has one, and takes back its message
/// where that has not gone out.
pub(crate) fn end_for_check(
    transaction: &Transaction<'_>,
    check: CheckId,
    how: HandOutEnd,
    now: i64,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "UPDATE task_message_deliveries SET state = 'cancelled', updated_at = ?2,
             resolution_reason = 'its check was answered or given to another worker'
         WHERE state = 'queued' AND message_id IN (
             SELECT message_id FROM check_hand_outs WHERE check_id = ?1 AND ended_at IS NULL)",
        params![check.to_string(), now],
    )?;
    transaction.execute(
        "UPDATE check_hand_outs SET ended_at = ?2, ended_as = ?3
         WHERE check_id = ?1 AND ended_at IS NULL",
        params![check.to_string(), now, how.as_str()],
    )?;
    Ok(())
}

/// An open hand-out, and how far its message got.
struct HandOut {
    id: i64,
    check: String,
    wakes: bool,
    handed_at: i64,
    delivery: String,
    delivered_at: Option<i64>,
    /// Whether the session it was delivered to still runs.
    there: bool,
    /// Its worker's session now.
    session: Option<String>,
    /// When its worker, the check delivered, last came to rest.
    rests_since: Option<i64>,
}

impl HandOut {
    /// Since when its worker rests with it, from what the last pass saw. One
    /// that worked since starts over: it may still be reading.
    fn rests_since(&self, now: i64, resting: &HashSet<WorkerSessionId>) -> Option<i64> {
        let rests = self.delivery == "delivered"
            && self
                .session
                .as_deref()
                .and_then(|live| live.parse().ok())
                .is_some_and(|live| resting.contains(&live));
        rests.then(|| self.rests_since.unwrap_or(now))
    }

    fn ends(&self, now: i64) -> Option<HandOutEnd> {
        match self.delivery.as_str() {
            "delivered" => {
                let arrived = self.delivered_at.unwrap_or(self.handed_at);
                (!self.there
                    || self
                        .rests_since
                        .is_some_and(|since| since + RESTS_WITHIN <= now)
                    || arrived + ANSWERS_WITHIN <= now)
                    .then_some(HandOutEnd::Unanswered)
            }
            // Being typed now: the next pass knows.
            "dispatching" => None,
            "queued" | "uncertain" => {
                let within = if self.wakes {
                    WAKES_WITHIN
                } else {
                    ARRIVES_WITHIN
                };
                (self.handed_at + within <= now).then_some(HandOutEnd::Withdrawn)
            }
            _ => Some(HandOutEnd::Withdrawn),
        }
    }
}

/// Ends every hand-out whose worker left it or never got it, so its check can
/// be given out again.
fn end_stale(
    transaction: &Transaction<'_>,
    now: i64,
    resting: &HashSet<WorkerSessionId>,
) -> Result<bool, TaskStoreError> {
    let open = transaction
        .prepare(
            "SELECT hand.id, hand.rests_since, hand.check_id, hand.wakes, hand.handed_at, COALESCE(d.state, 'cancelled'),
                    m.delivered_at,
                    EXISTS (SELECT 1 FROM worker_sessions there
                            WHERE there.session_id = m.delivered_session_id
                              AND there.ended_at IS NULL),
                    (SELECT live.session_id FROM worker_sessions live
                     WHERE live.worker_id = hand.worker_id AND live.ended_at IS NULL LIMIT 1)
             FROM check_hand_outs hand
             LEFT JOIN task_messages m ON m.id = hand.message_id
             LEFT JOIN task_message_deliveries d ON d.message_id = hand.message_id
             WHERE hand.ended_at IS NULL ORDER BY hand.id",
        )?
        .query_map([], |row| {
            Ok(HandOut {
                id: row.get(0)?,
                rests_since: row.get(1)?,
                check: row.get(2)?,
                wakes: row.get(3)?,
                handed_at: row.get(4)?,
                delivery: row.get(5)?,
                delivered_at: row.get(6)?,
                there: row.get(7)?,
                session: row.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut ended = false;
    for mut hand_out in open {
        let rests_since = hand_out.rests_since(now, resting);
        if rests_since != hand_out.rests_since {
            transaction.execute(
                "UPDATE check_hand_outs SET rests_since = ?2 WHERE id = ?1",
                params![hand_out.id, rests_since],
            )?;
            hand_out.rests_since = rests_since;
        }
        if let Some(how) = hand_out.ends(now) {
            end_for_check(transaction, parse_check_id(&hand_out.check)?, how, now)?;
            ended = true;
        }
    }
    Ok(ended)
}

fn parse_check_id(value: &str) -> Result<CheckId, TaskStoreError> {
    value
        .parse()
        .map_err(|_| TaskStoreError::IntegrityFailure("a stored check id is invalid".into()))
}

/// What one pass did about a due check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckMove {
    /// Given to this worker.
    Given(CheckId, WorkerId),
    /// Nobody can read it, or three workers left it, so it became this task.
    Filed(TaskId),
}

/// A due check nobody has, and whose it can be.
struct DueCheck {
    id: CheckId,
    finished_by: Option<String>,
    stays_with: Option<String>,
    repository: Option<String>,
    /// Workers that left it, or were not woken for it, since it came due.
    left: i64,
}

fn due_checks(transaction: &Transaction<'_>, now: i64) -> Result<Vec<DueCheck>, TaskStoreError> {
    let rows = transaction
        .prepare(concat!(
            "SELECT c.id, t.assigned_worker_id,
                    (SELECT keeper.id FROM worker_profiles keeper
                     WHERE keeper.id = c.stays_with AND ",
            sharer!("keeper"),
            "), ",
            home_repository!("t.workspace"),
            ", (SELECT count(*) FROM check_hand_outs gone
                WHERE gone.check_id = c.id AND gone.handed_at >= c.due_at
                  AND (gone.ended_as = 'unanswered'
                       OR (gone.ended_as = 'withdrawn' AND gone.wakes)))
             FROM kept_checks c JOIN tasks t ON t.id = c.checks_task_id AND t.removed_at IS NULL
             WHERE c.result IS NULL AND c.due_at <= ?1
               AND NOT EXISTS (SELECT 1 FROM check_hand_outs open
                   WHERE open.check_id = c.id AND open.ended_at IS NULL)
             ORDER BY c.due_at, c.id LIMIT ?2"
        ))?
        .query_map(params![now, MAX_DUE_PER_PASS], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(id, finished_by, stays_with, repository, left)| {
            Ok(DueCheck {
                id: parse_check_id(&id)?,
                finished_by,
                stays_with,
                repository,
                left,
            })
        })
        .collect()
}

/// A worker that may be given a check, whether it runs or not.
struct Candidate {
    id: String,
    live: bool,
    /// Whether its message may wake it: nobody put it to sleep, and it has no
    /// check already on its way.
    may_be_woken: bool,
}

/// Those who may read `check`: the one it stays with, or its repository's
/// counting workers, main worker first.
fn candidates(
    transaction: &Transaction<'_>,
    check: &DueCheck,
) -> Result<Vec<Candidate>, TaskStoreError> {
    let candidates = transaction
        .prepare(concat!(
            "SELECT reader.id,
                    EXISTS (SELECT 1 FROM worker_sessions live
                            WHERE live.worker_id = reader.id AND live.ended_at IS NULL),
                    ",
            not_put_to_sleep!("reader.id"),
            " AND NOT ",
            has_a_check!("reader.id"),
            " FROM worker_profiles reader
             WHERE ",
            sharer!("reader"),
            // A worker the operator keeps out of shared work reads only a check
            // that stays with it (ADR 0330).
            " AND CASE WHEN ?1 IS NULL THEN reader.repository = ?2 AND reader.no_shared_work = 0
                   ELSE reader.id = ?1 END
             ORDER BY reader.created_at, reader.id"
        ))?
        .query_map(params![check.stays_with, check.repository], |row| {
            Ok(Candidate {
                id: row.get(0)?,
                live: row.get(1)?,
                may_be_woken: row.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(candidates)
}

/// Gives out the first due check somebody can be given now, or files the task
/// one became. `free` is who may be handed work.
pub(crate) fn next(
    transaction: &Transaction<'_>,
    now: i64,
    free: &HashMap<String, Vec<FreeWorker>>,
) -> Result<Option<CheckMove>, TaskStoreError> {
    for due in due_checks(transaction, now)? {
        if due.left >= LEFT_BEFORE_A_TASK {
            let needs = "nobody answered it in three hand-outs, so it takes somebody's own time.";
            return Ok(Some(file(transaction, due.id, needs, now)?));
        }
        let readers = candidates(transaction, &due)?;
        if readers.is_empty() {
            let needs =
                "a worker to read it: Swarm knows none whose repository holds its task's folder.";
            return Ok(Some(file(transaction, due.id, needs, now)?));
        }
        let chosen = match free_reader(transaction, &due, &readers, free)? {
            Some(id) => Some((id, false)),
            // Nobody who could read it runs, so the main worker is woken, or
            // the one it stays with. Any other spare worker never is, and
            // whether a named one may be is its operator's limits' to say
            // (ADR 0250).
            None if readers.iter().all(|reader| !reader.live) => readers
                .first()
                .filter(|main| main.may_be_woken)
                .map(|main| (main.id.clone(), true)),
            None => None,
        };
        let Some((worker, wakes)) = chosen else {
            continue;
        };
        let worker = parse_worker_id(&worker)?;
        if !give(transaction, due.id, worker, wakes, now)? {
            return Ok(None);
        }
        return Ok(Some(CheckMove::Given(due.id, worker)));
    }
    Ok(None)
}

/// The free worker that takes `due`: one that has not had it, then the one
/// that did the work, then the one with the least waiting of its own.
fn free_reader(
    transaction: &Transaction<'_>,
    due: &DueCheck,
    readers: &[Candidate],
    free: &HashMap<String, Vec<FreeWorker>>,
) -> Result<Option<String>, TaskStoreError> {
    let mut takers = Vec::new();
    for worker in free.values().flatten() {
        if worker.own_goes_first() || !readers.iter().any(|reader| reader.id == worker.id) {
            continue;
        }
        let had_it: i64 = transaction.query_row(
            "SELECT count(*) FROM check_hand_outs WHERE check_id = ?1 AND worker_id = ?2",
            params![due.id.to_string(), worker.id],
            |row| row.get(0),
        )?;
        let did_the_work = due.finished_by.as_deref() == Some(worker.id.as_str());
        takers.push((had_it, !did_the_work, worker.own_place(), worker.id.clone()));
    }
    Ok(takers
        .into_iter()
        .min_by(|one, other| {
            (one.0, one.1)
                .cmp(&(other.0, other.1))
                .then(other.2.cmp(&one.2))
                .then(one.3.cmp(&other.3))
        })
        .map(|(_, _, _, id)| id))
}

fn file(
    transaction: &Transaction<'_>,
    id: CheckId,
    needs: &str,
    now: i64,
) -> Result<CheckMove, TaskStoreError> {
    let check = due_check(transaction, id)?;
    let task = turn_into_task(transaction, &check, needs, None, now)?;
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(CheckMove::Filed(task))
}

fn due_check(transaction: &Transaction<'_>, id: CheckId) -> Result<TaskCheck, TaskStoreError> {
    read_check(transaction, id)?
        .ok_or_else(|| TaskStoreError::IntegrityFailure("a due check is gone".into()))
}

/// Sends the check to `worker`. False when the message queue is full, and the
/// next pass tries again.
fn give(
    transaction: &Transaction<'_>,
    id: CheckId,
    worker: WorkerId,
    wakes: bool,
    now: i64,
) -> Result<bool, TaskStoreError> {
    let check = due_check(transaction, id)?;
    let message = match TaskStore::insert_task_message(
        transaction,
        check.checks_task_id,
        MessageEnd::swarm(),
        MessageEnd::worker(worker),
        &what_it_says(&check),
        now,
    ) {
        Ok(message) => message,
        Err(TaskStoreError::TaskMessageQueueFull) => return Ok(false),
        Err(error) => return Err(error),
    };
    transaction.execute(
        "INSERT INTO check_hand_outs (check_id, worker_id, message_id, wakes, handed_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id.to_string(), worker.to_string(), message.id, wakes, now],
    )?;
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(true)
}

/// The most of a check's reading or bar a message carries, in bytes. The
/// longest of either is 600 characters, and `swarm_list_checks` has it whole.
const MAX_QUOTED_BYTES: usize = 1200;

/// What the worker given a check reads.
fn what_it_says(check: &TaskCheck) -> String {
    format!(
        "A check is due, and Swarm has given it to you. It is a short read, not a task: there is \
         nothing to start, and it is yours to answer as an assigned task would be. It reads what \
         this task shipped.\n\n\
         Check: {what}\n\
         Pass when: {bar}\n\n\
         Read it, then call swarm_record_check_result with check_id \"{id}\":\n\
         - result \"pass\" or \"fail\", with read (what you read, with its numbers) and pass_when \
         (the bar above, word for word);\n\
         - result \"later\" with again_in_hours, when it cannot be read yet;\n\
         - result \"needs_work\", when it takes more than a read, with read saying what it needs.\n\n\
         A pass is written on this task and nothing else happens. A fail files one task with what \
         you read. Change nothing for it. Then rest or go on: your next work comes by itself.",
        what = clip(&check.what, MAX_QUOTED_BYTES),
        bar = clip(&check.pass_when, MAX_QUOTED_BYTES),
        id = check.id,
    )
}

/// The check a worker has and has not answered.
pub(crate) fn in_hand(
    connection: &rusqlite::Connection,
    worker: WorkerId,
) -> Result<Option<TaskCheck>, TaskStoreError> {
    let id: Option<String> = connection
        .query_row(
            "SELECT check_id FROM check_hand_outs WHERE worker_id = ?1 AND ended_at IS NULL",
            [worker.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    match id {
        Some(id) => read_check(connection, parse_check_id(&id)?),
        None => Ok(None),
    }
}

impl TaskStore {
    /// Ends the hand-outs nobody will answer, at the start of a delivery pass.
    pub(crate) fn end_stale_check_hand_outs(
        &self,
        now: i64,
        resting: &HashSet<WorkerSessionId>,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if end_stale(&transaction, now, resting)? {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// The check Swarm has given this worker and it has not answered.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable or the row does not
    /// read.
    pub fn check_in_hand(&self, worker: WorkerId) -> Result<Option<TaskCheck>, TaskStoreError> {
        in_hand(&*self.connection()?, worker)
    }
}
