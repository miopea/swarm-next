//! Work due in a repository that will not fit what it finishes (ADR 0264).
//!
//! The rule is [`swarm_domain::due_shortage`]. This gives it the open work the
//! ranking reads, and each repository's rate from its own closed days. A day
//! is counted once, after it ends, because reading the whole history on every
//! pass would not be cheap.
//!
//! Queen sees a shortage at once. The operator gets one card for a repository
//! that stays short for an hour, so confirming ten dates in a row does not
//! raise one halfway. Nothing here starts a worker or changes a date.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::str::FromStr;

use chrono::{Days, NaiveDate};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;
use swarm_domain::{
    ControlRoomEventKind, DecisionQuestion, DecisionRequestId, DecisionRequestKind,
    DecisionUrgency, DueShortage, DueWork, FINISH_RATE_DAYS, FinishRate, TaskDueDate, TaskId,
    WorkerId, due_shortages, due_work, worst_shortage,
};

use crate::night_watch::{NightWatchConfiguration, operators_clock};
use crate::ready_order::{open_waits, open_work};
use crate::ready_routing::home_repository;
use crate::shared_tasks::{parse_task_id, repository_label, sharer};
use crate::{NewDecisionRequest, TaskStore, TaskStoreError, insert_control_room_event};

/// How long a repository stays short before the operator is asked. Queen has
/// that hour first.
const DUE_CARD_GRACE_SECONDS: i64 = 60 * 60;
/// How long after an answer before the repository is asked about again.
const DUE_CARD_QUIET_SECONDS: i64 = 24 * 60 * 60;
/// The most tasks one card names. The rest are counted, and Queen has them all.
const MAX_NAMED_TASKS: usize = 12;
const MAX_TITLE_CHARS: usize = 140;

const KEEP_EVERY_DATE: &str = "Keep every date";
const WAKE_ANOTHER_WORKER: &str = "Wake another worker";

const FITS_AGAIN: &str =
    "Swarm took this card down: the work due by that day fits again (ADR 0264).";

pub(crate) fn migrate_due_fit(transaction: &Transaction<'_>, version: i64) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "-- What each repository handed in on a closed day. `work_waited` says
         -- Ready work waited there when the day began and when it ended: only
         -- such a day shows how much the repository can do.
         CREATE TABLE IF NOT EXISTS repository_days (
             day TEXT NOT NULL CHECK (day GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
             repository TEXT NOT NULL,
             handed_in INTEGER NOT NULL CHECK (handed_in >= 0),
             work_waited INTEGER NOT NULL CHECK (work_waited IN (0, 1)),
             PRIMARY KEY (day, repository)
         ) WITHOUT ROWID;
         -- Repositories with more work due than fits, as last read.
         CREATE TABLE IF NOT EXISTS due_shortages (
             repository TEXT PRIMARY KEY,
             since INTEGER NOT NULL,
             due_on TEXT NOT NULL,
             due INTEGER NOT NULL,
             fits INTEGER NOT NULL,
             handed_in INTEGER NOT NULL,
             days INTEGER NOT NULL CHECK (days > 0),
             over TEXT NOT NULL CHECK (json_valid(over)),
             -- Every day that is short, so a card about one of them stays
             -- while another is the worst.
             short_days TEXT NOT NULL CHECK (json_valid(short_days))
         );
         CREATE TABLE IF NOT EXISTS due_shortage_cards (
             decision_id TEXT PRIMARY KEY REFERENCES decision_requests(id),
             repository TEXT NOT NULL,
             due_on TEXT NOT NULL,
             over INTEGER NOT NULL CHECK (over > 0),
             created_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS due_shortage_cards_by_repository
             ON due_shortage_cards(repository);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// A repository with more work due than fits, for Queen's list and the card.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct DueWorkOver {
    /// The repository's folder name.
    pub repository: String,
    pub due_on: TaskDueDate,
    /// How many open tasks are due on that day or before it.
    pub due: u32,
    /// How many of them fit at the repository's own rate.
    pub fits: u32,
    /// What the rate was read from: tasks handed in, over this many days.
    pub handed_in: u32,
    pub days: u32,
    /// The tasks that come last, so the ones that do not fit.
    pub over: Vec<DueTaskOver>,
    /// When the repository was first seen short, Unix seconds.
    pub since: i64,
    /// The operator's pending card about it.
    pub decision_id: Option<DecisionRequestId>,
}

impl DueWorkOver {
    /// How many of the due tasks do not fit.
    fn late(&self) -> u32 {
        self.due.saturating_sub(self.fits)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct DueTaskOver {
    pub task_id: TaskId,
    pub title: String,
}

/// What one pass over the due work did.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DueWorkPass {
    pub filed: Vec<DecisionRequestId>,
    pub taken_down: usize,
    /// The Hive's pending decisions are at their limit. The next pass tries
    /// again.
    pub inbox_full: bool,
}

/// True when the card is one Swarm filed about due work. Only Swarm takes it
/// down.
pub(crate) fn is_due_card(
    connection: &rusqlite::Connection,
    decision: DecisionRequestId,
) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM due_shortage_cards WHERE decision_id = ?1)",
        [decision.to_string()],
        |row| row.get(0),
    )
}

impl TaskStore {
    /// Compares the due work of every repository with what it finishes, takes
    /// down the cards of those where it fits, and asks the operator about
    /// those that have been short for an hour.
    ///
    /// # Errors
    /// Returns a persistence error. A full inbox is not one.
    pub fn settle_due_work(&self, now: i64) -> Result<DueWorkPass, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let due = due_work(&open_work(&transaction)?, &open_waits(&transaction)?);
        let short = shortages(&transaction, &due, now)?;
        store_shortages(&transaction, &short, now)?;
        let mut pass = DueWorkPass {
            taken_down: take_down_cards_that_fit(&transaction, now)?,
            ..DueWorkPass::default()
        };
        file_cards(&transaction, now, &mut pass)?;
        if pass.taken_down > 0 || !pass.filed.is_empty() {
            insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
        }
        transaction.commit()?;
        Ok(pass)
    }

    /// The repositories with more work due than fits, the longest short first.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn due_work_over(&self) -> Result<Vec<DueWorkOver>, TaskStoreError> {
        Ok(read_shortages(&*self.connection()?)?
            .into_iter()
            .map(|(_, over)| over)
            .collect())
    }
}

/// Every repository that is short, with the rate it was read from.
fn shortages(
    transaction: &Transaction<'_>,
    due: &[DueWork],
    now: i64,
) -> Result<Vec<(String, FinishRate, Vec<DueShortage>)>, TaskStoreError> {
    if due.is_empty() {
        return Ok(Vec::new());
    }
    let clock = operators_clock(transaction)?;
    let today = clock.local_day(now)?;
    count_closed_days(transaction, &clock, today)?;
    let rates = finish_rates(transaction)?;
    let homes = transaction
        .prepare(concat!(
            "SELECT t.id, ",
            home_repository!("t.workspace"),
            " FROM tasks t WHERE t.removed_at IS NULL
                AND t.state IN ('ready', 'active', 'blocked')"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<HashMap<String, Option<String>>, _>>()?;
    let mut by_repository: BTreeMap<&str, Vec<DueWork>> = BTreeMap::new();
    for work in due {
        if let Some(Some(repository)) = homes.get(&work.id.to_string()) {
            by_repository.entry(repository).or_default().push(*work);
        }
    }
    let mut ends = BTreeMap::from([(due_date(today)?, day_end(&clock, today)?)]);
    for work in due {
        ends.insert(work.due_on, day_end(&clock, calendar_day(work.due_on)?)?);
    }
    let today = due_date(today)?;
    Ok(by_repository
        .into_iter()
        .filter_map(|(repository, due)| {
            let rate = rates.get(repository).copied()?;
            let short = due_shortages(&due, rate, now, today, |day| {
                ends.get(&day).copied().unwrap_or(now)
            });
            (!short.is_empty()).then(|| (repository.to_owned(), rate, short))
        })
        .collect())
}

/// Adds the closed days of the last week that were not counted yet, and drops
/// the ones before it.
fn count_closed_days(
    transaction: &Transaction<'_>,
    clock: &NightWatchConfiguration,
    today: NaiveDate,
) -> Result<(), TaskStoreError> {
    let mut missing = Vec::new();
    for back in (1..=u64::from(FINISH_RATE_DAYS)).rev() {
        let day = today
            .checked_sub_days(Days::new(back))
            .ok_or_else(|| unreadable("day"))?;
        let counted: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM repository_days WHERE day = ?1)",
            [day.to_string()],
            |row| row.get(0),
        )?;
        if !counted {
            missing.push(ClosedDay {
                day,
                began: clock.start_of_day(day)?,
                ended: day_end(clock, day)?,
                repositories: HashMap::new(),
            });
        }
        if back == u64::from(FINISH_RATE_DAYS) {
            transaction.execute(
                "DELETE FROM repository_days WHERE day < ?1",
                [day.to_string()],
            )?;
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    read_days(transaction, &mut missing)?;
    let repositories = transaction
        .prepare(concat!(
            "SELECT DISTINCT profile.repository FROM worker_profiles profile WHERE ",
            sharer!("profile")
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<BTreeSet<String>, _>>()?;
    for day in &missing {
        for repository in &repositories {
            let seen = day
                .repositories
                .get(repository)
                .copied()
                .unwrap_or_default();
            transaction.execute(
                "INSERT INTO repository_days (day, repository, handed_in, work_waited)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    day.day.to_string(),
                    repository,
                    seen.handed_in,
                    seen.waited_at_start && seen.waited_at_end
                ],
            )?;
        }
    }
    Ok(())
}

/// A day that is over, and what each repository did in it.
struct ClosedDay {
    day: NaiveDate,
    began: i64,
    ended: i64,
    repositories: HashMap<String, RepositoryDay>,
}

#[derive(Clone, Copy, Default)]
struct RepositoryDay {
    handed_in: u32,
    waited_at_start: bool,
    waited_at_end: bool,
}

/// Reads every task's moves once, for all the missing days together. A Check
/// task, of before ADR 0324, was Swarm's own follow-up and waited by design, so
/// it counts for neither.
fn read_days(transaction: &Transaction<'_>, days: &mut [ClosedDay]) -> Result<(), TaskStoreError> {
    let homes = transaction
        .prepare(concat!(
            "SELECT t.id, ",
            home_repository!("t.workspace"),
            " FROM tasks t WHERE NOT EXISTS
                (SELECT 1 FROM task_checks filed WHERE filed.task_id = t.id)"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<HashMap<String, Option<String>>, _>>()?;
    let mut moves: HashMap<String, Vec<(i64, String)>> = HashMap::new();
    let mut statement = transaction.prepare(
        "SELECT task_id, occurred_at, to_state FROM task_activity
         WHERE kind IN ('created', 'state_changed') AND to_state IS NOT NULL
         ORDER BY sequence",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        moves
            .entry(row.get(0)?)
            .or_default()
            .push((row.get(1)?, row.get(2)?));
    }
    for (task, moves) in moves {
        let Some(Some(repository)) = homes.get(&task) else {
            continue;
        };
        let handed_in = moves
            .iter()
            .find(|(_, to)| matches!(to.as_str(), "review" | "awaiting_release" | "completed"))
            .map(|(at, _)| *at);
        let ready_at = |moment: i64| {
            moves
                .iter()
                .take_while(|(at, _)| *at <= moment)
                .last()
                .is_some_and(|(_, to)| to == "ready")
        };
        for day in &mut *days {
            let seen = day.repositories.entry(repository.clone()).or_default();
            seen.handed_in +=
                u32::from(handed_in.is_some_and(|at| (day.began..day.ended).contains(&at)));
            seen.waited_at_start |= ready_at(day.began);
            seen.waited_at_end |= ready_at(day.ended);
        }
    }
    Ok(())
}

/// What each repository handed in on its days that show a limit.
fn finish_rates(
    transaction: &Transaction<'_>,
) -> Result<HashMap<String, FinishRate>, TaskStoreError> {
    Ok(transaction
        .prepare(
            "SELECT repository, SUM(handed_in), COUNT(*) FROM repository_days
             WHERE work_waited = 1 GROUP BY repository",
        )?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                FinishRate {
                    handed_in: row.get(1)?,
                    days: row.get(2)?,
                },
            ))
        })?
        .collect::<Result<_, _>>()?)
}

/// Keeps the shortages as they stand now. A repository keeps the moment it was
/// first short until it is not.
fn store_shortages(
    transaction: &Transaction<'_>,
    short: &[(String, FinishRate, Vec<DueShortage>)],
    now: i64,
) -> Result<(), TaskStoreError> {
    let before = transaction
        .prepare("SELECT repository FROM due_shortages")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for repository in before {
        if !short.iter().any(|(still, _, _)| *still == repository) {
            transaction.execute(
                "DELETE FROM due_shortages WHERE repository = ?1",
                [repository],
            )?;
        }
    }
    let json = |error: serde_json::Error| TaskStoreError::IntegrityFailure(error.to_string());
    for (repository, rate, days) in short {
        let Some(short) = worst_shortage(days) else {
            continue;
        };
        let over = serde_json::to_string(&short.over).map_err(json)?;
        let days = days.iter().map(|day| day.due_on).collect::<Vec<_>>();
        let days = serde_json::to_string(&days).map_err(json)?;
        transaction.execute(
            "INSERT INTO due_shortages
                 (repository, since, due_on, due, fits, handed_in, days, over, short_days)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(repository) DO UPDATE SET due_on = excluded.due_on,
                 due = excluded.due, fits = excluded.fits, handed_in = excluded.handed_in,
                 days = excluded.days, over = excluded.over, short_days = excluded.short_days
             WHERE (due_on, due, fits, handed_in, days, over, short_days)
                 IS NOT (excluded.due_on, excluded.due, excluded.fits, excluded.handed_in,
                         excluded.days, excluded.over, excluded.short_days)",
            params![
                repository,
                now,
                short.due_on.to_string(),
                short.due,
                short.fits,
                rate.handed_in,
                rate.days,
                over,
                days
            ],
        )?;
    }
    Ok(())
}

/// The stored shortages, each with its repository's full name.
fn read_shortages(
    connection: &rusqlite::Connection,
) -> Result<Vec<(String, DueWorkOver)>, TaskStoreError> {
    let rows = connection
        .prepare(
            "SELECT short.repository, short.since, short.due_on, short.due, short.fits,
                    short.handed_in, short.days,
                    (SELECT card.decision_id FROM due_shortage_cards card
                     JOIN decision_requests d ON d.id = card.decision_id
                     WHERE d.state = 'pending' AND card.repository = short.repository),
                    (SELECT json_group_array(json_array(task.id, task.title)) FROM (
                        SELECT task.id, task.title FROM json_each(short.over) named
                        JOIN tasks task ON task.id = named.value ORDER BY named.key) task)
             FROM due_shortages short ORDER BY short.since, short.repository",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get(1)?,
                row.get::<_, String>(2)?,
                (row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?),
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(
            |(repository, since, due_on, (due, fits, handed_in, days), card, over)| {
                let named: Vec<(String, String)> =
                    serde_json::from_str(&over).map_err(|_| unreadable("task"))?;
                Ok((
                    repository.clone(),
                    DueWorkOver {
                        repository: repository_label(&repository),
                        due_on: due_on.parse().map_err(|_| unreadable("day"))?,
                        due,
                        fits,
                        handed_in,
                        days,
                        over: named
                            .into_iter()
                            .map(|(id, title)| {
                                Ok(DueTaskOver {
                                    task_id: parse_task_id(&id)?,
                                    title,
                                })
                            })
                            .collect::<Result<_, TaskStoreError>>()?,
                        since,
                        decision_id: card
                            .map(|id| DecisionRequestId::from_str(&id))
                            .transpose()
                            .map_err(|_| unreadable("decision"))?,
                    },
                ))
            },
        )
        .collect()
}

/// Takes down every pending card whose repository is no longer short by the
/// day it names.
fn take_down_cards_that_fit(
    transaction: &Transaction<'_>,
    now: i64,
) -> Result<usize, TaskStoreError> {
    let ended = transaction
        .prepare(
            "SELECT card.decision_id FROM due_shortage_cards card
             JOIN decision_requests d ON d.id = card.decision_id
             WHERE d.state = 'pending' AND NOT EXISTS (
                 SELECT 1 FROM due_shortages short, json_each(short.short_days) day
                 WHERE short.repository = card.repository AND day.value = card.due_on)
             ORDER BY card.decision_id",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for decision in &ended {
        transaction.execute(
            "UPDATE decision_requests SET state = 'withdrawn', withdrawn_at = ?2,
                 withdrawn_by_worker_id = NULL, withdrawal_reason = ?3, updated_at = ?2
             WHERE id = ?1 AND state = 'pending'",
            params![decision, now, FITS_AGAIN],
        )?;
        let id = DecisionRequestId::from_str(decision).map_err(|_| unreadable("decision"))?;
        crate::decision_clarification::cancel_queued(transaction, id)?;
    }
    Ok(ended.len())
}

/// Files a card for each repository that has been short for an hour and has
/// none waiting. An answer holds for the whole repository for a day, and for
/// the due date it was about until more is over than its card said.
fn file_cards(
    transaction: &Transaction<'_>,
    now: i64,
    pass: &mut DueWorkPass,
) -> Result<(), TaskStoreError> {
    let Some(queen) = transaction
        .query_row(
            "SELECT id FROM worker_profiles WHERE role = 'queen' AND archived_at IS NULL
             ORDER BY created_at, id LIMIT 1",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(());
    };
    let queen = WorkerId::from_str(&queen).map_err(|_| unreadable("worker"))?;
    for (repository, short) in read_shortages(transaction)? {
        let answered: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM due_shortage_cards card
                 JOIN decision_requests d ON d.id = card.decision_id
                 WHERE card.repository = ?1 AND d.state = 'resolved'
                   AND (d.resolved_at > ?4 OR (card.due_on = ?2 AND card.over >= ?3)))",
            params![
                repository,
                short.due_on.to_string(),
                short.late(),
                now - DUE_CARD_QUIET_SECONDS
            ],
            |row| row.get(0),
        )?;
        if answered || short.decision_id.is_some() || now - short.since < DUE_CARD_GRACE_SECONDS {
            continue;
        }
        match file_card(transaction, queen, (&repository, &short), now) {
            Ok(id) => {
                transaction.execute(
                    "INSERT INTO due_shortage_cards
                         (decision_id, repository, due_on, over, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        id.to_string(),
                        repository,
                        short.due_on.to_string(),
                        short.late(),
                        now
                    ],
                )?;
                pass.filed.push(id);
            }
            Err(TaskStoreError::DecisionInboxFull) => {
                pass.inbox_full = true;
                return Ok(());
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Every word of it is Swarm's. It is filed for Queen, who acts on the answer,
/// and hangs off no task: a task with a pending card cannot start.
fn file_card(
    transaction: &Transaction<'_>,
    queen: WorkerId,
    (repository, short): (&str, &DueWorkOver),
    now: i64,
) -> Result<DecisionRequestId, TaskStoreError> {
    let asleep = transaction
        .prepare(concat!(
            "SELECT profile.name FROM worker_profiles profile WHERE profile.repository = ?1 AND ",
            sharer!("profile"),
            " AND NOT EXISTS (SELECT 1 FROM worker_sessions live
                  WHERE live.worker_id = profile.id AND live.ended_at IS NULL)
              ORDER BY profile.created_at, profile.id"
        ))?
        .query_map([repository], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    let name = excerpt(&short.repository, 80);
    let day = day_in_words(short.due_on);
    let today = due_date(operators_clock(transaction)?.local_day(now)?)?;
    let (until, late) = if short.due_on < today {
        ("the end of today", "will wait longer")
    } else {
        ("then", "will be late")
    };
    let over = short.late();
    let fit = if short.fits == 0 { "fit" } else { "all fit" };
    let question = DecisionQuestion {
        header: "Due work".to_owned(),
        question: format!(
            "What gives way in {name}? To move the date instead, answer with the new day."
        ),
        options: Vec::new(),
        option_descriptions: BTreeMap::new(),
        multi_select: false,
    };
    crate::decisions::insert_swarm_card(
        transaction,
        &NewDecisionRequest {
            requesting_worker_id: queen,
            task_id: None,
            kind: DecisionRequestKind::Input,
            urgency: DecisionUrgency::Normal,
            title: &format!("{} due in {name} by {day} will not {fit}", tasks(short.due)),
            summary: &format!(
                "{} due in {name} by {day}. At its usual rate it finishes {} of them by {until}, \
                 so {over} {late} unless something gives.",
                are(short.due),
                about(short.fits)
            ),
            reason: &card_reason(short, &day, until),
            risk: "If nothing gives, the tasks that come last are the ones that are late, \
                   because due work goes by its date and then by what frees the most.",
            evidence: &card_evidence(short),
            suggested_action: "",
            allowed_actions: &[],
            operator_actions: &[],
            questions: &[with_options(question, over, &asleep)],
            deadline: None,
            requested_command: None,
            requested_script: None,
        },
    )
}

/// The choices, each with what happens when it is pressed. Waking a worker is
/// offered only while one of the repository's sleeps.
fn with_options(mut question: DecisionQuestion, over: u32, asleep: &[String]) -> DecisionQuestion {
    let take_off = if over == 1 {
        "Take the date off the last one".to_owned()
    } else {
        format!("Take the date off the last {over}")
    };
    let mut offered = vec![(
        take_off,
        "Queen takes the due date off the tasks that come last, or off the work that waits on \
         them. They stay on the board and go by their priority and how long they have waited."
            .to_owned(),
    )];
    if !asleep.is_empty() {
        offered.push((
            WAKE_ANOTHER_WORKER.to_owned(),
            format!(
                "Queen starts {}. Your limits for spare workers still apply to her. To start one \
                 whatever they say, start it yourself on the Workers page.",
                excerpt(&asleep.join(" or "), 200)
            ),
        ));
    }
    offered.push((
        KEEP_EVERY_DATE.to_owned(),
        "Nothing changes. Swarm asks nothing more about this repository for a day, and about \
         this due date only when more work is over."
            .to_owned(),
    ));
    for (label, says) in offered {
        question.option_descriptions.insert(label.clone(), says);
        question.options.push(label);
    }
    question
}

fn card_reason(short: &DueWorkOver, day: &str, until: &str) -> String {
    let mut reason = format!(
        "Swarm filed this card, not a worker (ADR 0264). {} due by {day}, counting what due work \
         waits on. At its usual rate this repository finishes {} of them by {until}.\n\nThe \
         ones that come last:\n",
        are(short.due),
        about(short.fits)
    );
    for task in short.over.iter().take(MAX_NAMED_TASKS) {
        let _ = writeln!(
            reason,
            "- \"{}\" ({})",
            excerpt(&task.title, MAX_TITLE_CHARS),
            task.task_id
        );
    }
    if short.over.len() > MAX_NAMED_TASKS {
        let _ = writeln!(
            reason,
            "- and {} more, which Queen has in her list.",
            short.over.len() - MAX_NAMED_TASKS
        );
    }
    reason.push_str("\nSwarm starts no worker and changes no date because of this.");
    reason
}

fn card_evidence(short: &DueWorkOver) -> String {
    format!(
        "{} handed in {} over the {} of the last {FINISH_RATE_DAYS} when work was waiting there \
         from morning to night. Tasks differ in size and the rate moves from day to day, so read \
         the number as a warning, not a forecast. Swarm takes this card down when the work fits \
         again.",
        short.repository,
        tasks(short.handed_in),
        if short.days == 1 {
            "1 day".to_owned()
        } else {
            format!("{} days", short.days)
        }
    )
}

fn tasks(count: u32) -> String {
    if count == 1 {
        "1 task".to_owned()
    } else {
        format!("{count} tasks")
    }
}

fn about(count: u32) -> String {
    if count == 0 {
        "none".to_owned()
    } else {
        format!("about {count}")
    }
}

fn are(count: u32) -> String {
    if count == 1 {
        "1 task is".to_owned()
    } else {
        format!("{count} tasks are")
    }
}

/// "Dec 15, 2026".
fn day_in_words(day: TaskDueDate) -> String {
    calendar_day(day).map_or_else(
        |_| day.to_string(),
        |day| day.format("%b %-d, %Y").to_string(),
    )
}

fn excerpt(text: &str, limit: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= limit {
        return text;
    }
    let mut cut = text.chars().take(limit).collect::<String>();
    cut.push('…');
    cut
}

fn calendar_day(day: TaskDueDate) -> Result<NaiveDate, TaskStoreError> {
    day.to_string().parse().map_err(|_| unreadable("day"))
}

fn due_date(day: NaiveDate) -> Result<TaskDueDate, TaskStoreError> {
    day.to_string().parse().map_err(|_| unreadable("day"))
}

/// When a day ends on the operator's clock: when the next one starts.
fn day_end(clock: &NightWatchConfiguration, day: NaiveDate) -> Result<i64, TaskStoreError> {
    clock.start_of_day(day.succ_opt().ok_or_else(|| unreadable("day"))?)
}

fn unreadable(what: &str) -> TaskStoreError {
    TaskStoreError::IntegrityFailure(format!("invalid {what} in due work"))
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        DecisionRequest, DecisionRequestState, FactChange, ImportanceChange, ProviderKind,
        TaskActivityActor, TaskState, WorkerProfile, WorkerSessionId,
    };

    use super::*;

    const WORKSPACE: &str = "/projects/petal";
    const REPOSITORY: &str = "/projects/petal/.git";
    /// Noon on Dec 12, 2026 in New York, which is two and a half days before
    /// the 14th ends there.
    const NOON: i64 = 1_797_094_800;
    const HOUR: i64 = 60 * 60;
    const DAY: i64 = 24 * HOUR;

    struct Hive {
        store: TaskStore,
        queen: WorkerId,
        worker: WorkerProfile,
    }

    /// A repository with one worker, in a Hive whose days are New York's.
    fn hive() -> Hive {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/projects/hive").unwrap().id;
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, WORKSPACE, false, 1)
            .unwrap();
        store
            .set_worker_repository(worker.id, Some(REPOSITORY))
            .unwrap();
        let zone = NightWatchConfiguration::new(false, "America/New_York", 22 * 60, 7 * 60);
        store.set_night_watch_configuration(&zone.unwrap()).unwrap();
        Hive {
            store,
            queen,
            worker,
        }
    }

    impl Hive {
        /// A task with exactly these moves behind it.
        fn task(&self, title: &str, moves: &[(i64, &str)]) -> TaskId {
            let task = self.store.create_task(title, WORKSPACE).unwrap().id;
            let connection = self.store.connection().unwrap();
            connection
                .execute(
                    "DELETE FROM task_activity WHERE task_id = ?1",
                    [task.to_string()],
                )
                .unwrap();
            for (at, to) in moves {
                connection
                    .execute(
                        "INSERT INTO task_activity (task_id, kind, to_state, occurred_at)
                         VALUES (?1, 'state_changed', ?2, ?3)",
                        params![task.to_string(), to, at],
                    )
                    .unwrap();
            }
            if let Some((_, state)) = moves.last() {
                connection
                    .execute(
                        "UPDATE tasks SET state = ?2 WHERE id = ?1",
                        params![task.to_string(), state],
                    )
                    .unwrap();
            }
            task
        }

        /// The week before: `a_day` tasks handed in on each day, with work
        /// waiting all the while.
        fn week_of(&self, a_day: i64) {
            self.task("Waited all week", &[(NOON - 30 * DAY, "ready")]);
            for day in 1..=7 {
                for task in 0..a_day {
                    let ended = NOON - day * DAY + task;
                    self.task(
                        "Done",
                        &[
                            (ended - HOUR, "ready"),
                            (ended, "review"),
                            (ended + 60, "completed"),
                        ],
                    );
                }
            }
        }

        fn due(&self, title: &str, on: Option<&str>) -> TaskId {
            let task = self.task(title, &[(NOON - HOUR, "ready")]);
            self.set_due(task, on);
            task
        }

        fn set_due(&self, task: TaskId, on: Option<&str>) {
            let change = ImportanceChange {
                due_on: on.map_or(FactChange::Clear, |on| FactChange::Set(on.parse().unwrap())),
                ..ImportanceChange::default()
            };
            self.store
                .set_task_importance(task, change, &TaskActivityActor::operator(), "The plan", 0)
                .unwrap();
        }

        fn short(&self) -> Option<DueWorkOver> {
            let mut short = self.store.due_work_over().unwrap();
            assert!(short.len() < 2);
            short.pop()
        }

        fn settle(&self, now: i64) -> DueWorkPass {
            self.store.settle_due_work(now).unwrap()
        }

        fn card(&self, id: DecisionRequestId) -> DecisionRequest {
            self.store.get_decision_request(id).unwrap()
        }

        fn answer(&self, id: DecisionRequestId, with: &str, at: i64) {
            let questions = self.card(id).questions;
            let answers = BTreeMap::from([("Due work".to_owned(), vec![with.to_owned()])]);
            self.store
                .answer_decision_request_from_snapshot(id, &answers, "", "web", Some(&questions))
                .unwrap();
            self.store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE decision_requests SET resolved_at = ?2 WHERE id = ?1",
                    params![id.to_string(), at],
                )
                .unwrap();
        }
    }

    #[test]
    fn queen_sees_due_work_that_will_not_fit_at_once_and_the_operator_after_an_hour() {
        let hive = hive();
        hive.week_of(2);
        let due = (0..9)
            .map(|task| hive.due(&format!("Launch part {task}"), Some("2026-12-14")))
            .collect::<Vec<_>>();

        // 2 a day for two and a half days is 5 of the 9.
        assert_eq!(hive.settle(NOON), DueWorkPass::default());
        let short = hive.short().unwrap();
        assert_eq!(
            (short.repository.as_str(), short.due_on.to_string()),
            ("petal", "2026-12-14".to_owned())
        );
        assert_eq!((short.due, short.fits, short.over.len()), (9, 5, 4));
        assert_eq!((short.handed_in, short.days), (14, 7));
        assert!(short.over.iter().all(|task| due.contains(&task.task_id)));
        assert_eq!((short.since, short.decision_id), (NOON, None));

        assert!(hive.settle(NOON + HOUR - 1).filed.is_empty());
        let filed = hive.settle(NOON + HOUR).filed;
        assert_eq!(filed.len(), 1);
        assert_eq!(hive.short().unwrap().decision_id, Some(filed[0]));
        assert!(hive.settle(NOON + HOUR + 60).filed.is_empty(), "one card");

        let card = hive.card(filed[0]);
        assert_eq!(card.requesting_worker_id, hive.queen);
        assert_eq!(card.task_id, None);
        assert_eq!(
            card.title,
            "9 tasks due in petal by Dec 14, 2026 will not all fit"
        );
        assert_eq!(
            card.questions[0].options,
            [
                "Take the date off the last 5",
                "Wake another worker",
                "Keep every date"
            ]
        );
        assert!(card.reason.contains("\"Launch part "), "{}", card.reason);
        assert!(!card.reason.contains("more, "), "{}", card.reason);
        assert!(card.evidence.contains("14 tasks over the 7 days"));
        assert!(card.questions[0].option_descriptions["Wake another worker"].contains("Petal"));
    }

    /// Waking a worker is an answer only while one sleeps.
    #[test]
    fn a_card_offers_to_wake_a_worker_only_when_one_sleeps() {
        let hive = hive();
        hive.week_of(1);
        for _ in 0..4 {
            hive.due("Launch", Some("2026-12-13"));
        }
        hive.store
            .bind_worker_session(hive.worker.id, WorkerSessionId::new())
            .unwrap();
        hive.settle(NOON);
        let filed = hive.settle(NOON + HOUR).filed;
        assert_eq!(
            hive.card(filed[0]).questions[0].options,
            ["Take the date off the last 3", "Keep every date"]
        );
        assert!(
            hive.card(filed[0])
                .summary
                .contains("it finishes about 1 of them by then, so 3 will be late")
        );
    }

    #[test]
    fn the_card_goes_when_the_work_fits_and_stays_while_another_day_is_worse() {
        let hive = hive();
        hive.week_of(1);
        let due = (0..4)
            .map(|_| hive.due("Launch", Some("2026-12-13")))
            .collect::<Vec<_>>();
        hive.settle(NOON);
        let card = hive.settle(NOON + HOUR).filed[0];

        // The 20th is now the worst day, and the 13th is still short.
        for _ in 0..12 {
            hive.due("After the launch", Some("2026-12-20"));
        }
        assert_eq!(hive.settle(NOON + HOUR), DueWorkPass::default());
        let short = hive.short().unwrap();
        assert_eq!(short.due_on.to_string(), "2026-12-20");
        assert_eq!(short.decision_id, Some(card));

        // The 13th fits again: its card goes, and the 20th gets its own.
        for task in &due[..3] {
            hive.set_due(*task, None);
        }
        let pass = hive.settle(NOON + HOUR);
        assert_eq!((pass.taken_down, pass.filed.len()), (1, 1));
        let gone = hive.card(card);
        assert_eq!(gone.state, DecisionRequestState::Withdrawn);
        assert_eq!(gone.withdrawal_reason.as_deref(), Some(FITS_AGAIN));
        let second = hive.card(pass.filed[0]);
        assert!(second.title.contains("Dec 20, 2026"));

        // A long list is named in part and counted in full.
        for _ in 0..20 {
            hive.due("After the launch", Some("2026-12-20"));
        }
        hive.answer(second.id, KEEP_EVERY_DATE, NOON + HOUR);
        let later = hive.settle(NOON + HOUR + DAY).filed;
        let short = hive.short().unwrap();
        let reason = hive.card(later[0]).reason;
        assert_eq!(reason.matches("\n- \"").count(), MAX_NAMED_TASKS);
        let more = short.over.len() - MAX_NAMED_TASKS;
        assert!(reason.contains(&format!("- and {more} more, ")), "{reason}");
    }

    #[test]
    fn an_answer_holds_for_a_day_and_then_until_more_is_over() {
        let hive = hive();
        hive.week_of(1);
        for _ in 0..12 {
            hive.due("Launch", Some("2026-12-18"));
        }
        hive.settle(NOON);
        let at = NOON + HOUR;
        let card = hive.settle(at).filed[0];
        hive.answer(card, KEEP_EVERY_DATE, at);

        // More is over within the day, and nobody is asked again.
        for _ in 0..3 {
            hive.due("One more", Some("2026-12-18"));
        }
        assert!(hive.settle(at + DAY - 1).filed.is_empty());
        assert_eq!(hive.settle(at + DAY).filed.len(), 1);
    }

    #[test]
    fn an_answer_stands_while_no_more_is_over_than_its_card_said() {
        let hive = hive();
        hive.week_of(1);
        let due = (0..12)
            .map(|_| hive.due("Launch", Some("2026-12-18")))
            .collect::<Vec<_>>();
        hive.settle(NOON);
        let at = NOON + HOUR;
        let card = hive.settle(at).filed[0];
        hive.answer(card, KEEP_EVERY_DATE, at);
        // Nothing was handed in for a day, so two fewer fit. Two fewer are due.
        hive.set_due(due[0], None);
        hive.set_due(due[1], None);
        assert!(hive.settle(at + DAY).filed.is_empty());
        assert!(hive.short().is_some(), "Queen still sees it");
        hive.set_due(due[0], Some("2026-12-18"));
        assert_eq!(hive.settle(at + DAY).filed.len(), 1);
    }

    /// Midnight makes the work overdue, not new: its card stays, and an answer
    /// about its date still stands.
    #[test]
    fn a_shortage_keeps_its_date_once_the_date_has_passed() {
        let hive = hive();
        hive.week_of(1);
        for _ in 0..4 {
            hive.due("Launch", Some("2026-12-12"));
        }
        hive.settle(NOON);
        let card = hive.settle(NOON + HOUR).filed[0];
        assert_eq!(hive.settle(NOON + DAY), DueWorkPass::default());
        let short = hive.short().unwrap();
        assert_eq!(short.due_on.to_string(), "2026-12-12");
        assert_eq!(short.decision_id, Some(card));

        hive.answer(card, KEEP_EVERY_DATE, NOON + DAY);
        assert_eq!(hive.settle(NOON + 4 * DAY), DueWorkPass::default());
        // One more is over, so it is asked about, and says it is late already.
        hive.due("One more", Some("2026-12-12"));
        let filed = hive.settle(NOON + 4 * DAY).filed;
        let summary = hive.card(filed[0]).summary;
        assert!(
            summary.contains("by the end of today, so 5 will wait longer"),
            "{summary}"
        );
    }

    /// The operator's question is not Queen's to take back.
    #[test]
    fn only_swarm_takes_the_card_down() {
        let hive = hive();
        hive.week_of(1);
        for _ in 0..4 {
            hive.due("Launch", Some("2026-12-13"));
        }
        hive.settle(NOON);
        let card = hive.settle(NOON + HOUR).filed[0];
        assert!(matches!(
            hive.store
                .withdraw_decision_request(card, hive.queen, "It fits"),
            Err(TaskStoreError::DueCardIsSwarms)
        ));
    }

    /// Two quiet days show no limit, so they do not lower the rate, and a
    /// Check is Swarm's own work.
    #[test]
    fn the_rate_counts_only_days_that_work_waited_through() {
        let hive = hive();
        // Ready from Dec 7 in the morning, so it waited through the 8th to
        // the 11th: the 5th, 6th and 7th began with nothing waiting.
        hive.task("Waited", &[(NOON - 5 * DAY, "ready")]);
        for day in 1..=6 {
            hive.task("Done", &[(NOON - day * DAY, "review")]);
        }
        let check = hive.task("Check", &[(NOON - DAY, "review")]);
        let checked = hive.task("Checked", &[]);
        hive.store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO task_checks (task_id, checks_task_id, what, after_seconds,
                     environment, pass_when, filed_at)
                 VALUES (?1, ?2, 'It holds', 0, 'development', 'It holds', 0)",
                params![check.to_string(), checked.to_string()],
            )
            .unwrap();
        for _ in 0..5 {
            hive.due("Launch", Some("2026-12-12"));
        }
        hive.settle(NOON);
        let short = hive.short().unwrap();
        assert_eq!((short.handed_in, short.days), (4, 4));

        // A closed day was counted once: what is said of it later is not read.
        hive.task("Said later", &[(NOON - DAY, "review")]);
        hive.settle(NOON + 60);
        assert_eq!(hive.short().unwrap().handed_in, 4);
        // The next morning the 12th is counted too.
        hive.settle(NOON + DAY);
        let short = hive.short().unwrap();
        assert_eq!((short.handed_in, short.days), (4, 5));
    }

    /// No limit was seen, so nothing is said, however much is due.
    #[test]
    fn a_repository_with_no_waiting_work_is_not_warned_about() {
        let hive = hive();
        hive.task("Done", &[(NOON - DAY, "review")]);
        for _ in 0..20 {
            hive.due("Launch", Some("2026-12-12"));
        }
        hive.settle(NOON);
        assert_eq!(hive.short(), None);
        assert!(hive.settle(NOON + HOUR).filed.is_empty());
    }

    /// What a due task waits on is due with it, and named when it comes last.
    #[test]
    fn work_that_due_work_waits_on_is_counted_with_it() {
        let hive = hive();
        hive.week_of(1);
        let launch = hive.due("Launch", Some("2026-12-13"));
        let needed = hive.task("Needed first", &[(NOON - HOUR, "ready")]);
        hive.settle(NOON);
        assert_eq!(hive.short(), None);
        hive.store
            .add_task_prerequisite(
                launch,
                needed,
                "Needs it",
                &TaskActivityActor::operator(),
                NOON,
            )
            .unwrap();
        assert_eq!(hive.store.get_task(needed).unwrap().state, TaskState::Ready);
        hive.settle(NOON);
        let short = hive.short().unwrap();
        assert_eq!((short.due, short.fits), (2, 1));
        assert_eq!(short.over[0].task_id, launch);
    }

    /// Work waits there and none of it is done: the card says so plainly.
    #[test]
    fn a_repository_that_finishes_nothing_is_said_to_finish_none() {
        let hive = hive();
        hive.week_of(0);
        hive.due("Launch", Some("2026-12-20"));
        hive.settle(NOON);
        let card = hive.card(hive.settle(NOON + HOUR).filed[0]);
        assert_eq!(
            card.title,
            "1 task due in petal by Dec 20, 2026 will not fit"
        );
        assert!(
            card.summary
                .contains("it finishes none of them by then, so 1 will")
        );
    }
}
