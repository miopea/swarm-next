//! The operator's morning notice (ADR 0256, one since ADR 0345): what has
//! waited on them a day or more, with the prompts nobody answered (ADR 0275)
//! and the releases held (ADR 0303), then what Queen did on her own since the
//! morning before.
//!
//! It is an ordinary read-later notice (ADR 0209), posted once each morning at
//! the end of Night Watch (07:00 New York on this Hive), and recorded per
//! morning so a second pass, or a reload, never posts it twice.

use std::fmt::Write as _;

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{NOTICE_BODY_MAX_BYTES, NOTICE_TITLE_MAX_CHARS};

use crate::night_watch::NightWatchConfiguration;
use crate::release_cards::excerpt;
use crate::{OperatorWait, TaskStore, TaskStoreError};

const DAY: i64 = 86_400;
/// A morning missed by more than this is skipped rather than posted late: a
/// "this morning" list read in the evening says what was true hours ago.
const LATE_LIMIT: i64 = 6 * 3_600;
/// The most items each list in the notice holds; the rest are counted.
const MAX_ITEMS: usize = 10;
/// What each half of the notice may hold: what waits, and what Queen did.
const HALF: usize = NOTICE_BODY_MAX_BYTES / 2;
/// The most items under each of Queen's own headings.
const MAX_QUEEN_ITEMS: usize = 5;
/// How much of a title, and of what somebody wrote, one line quotes. The task
/// has the rest: whole ones made the notice a wall of text (ADR 0346).
pub(crate) const LINE_TITLE: usize = 90;
pub(crate) const LINE_WORDS: usize = 160;
/// The most open tasks named under one card.
const MAX_HELD_TASKS: usize = 3;

const QUEEN_DID: &str = "What Queen did since yesterday morning";

const WAITING: &str = "waiting";
const QUEEN: &str = "queen";

pub(crate) fn migrate_daily_notices(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS daily_notices (
             morning INTEGER NOT NULL CHECK (morning >= 0),
             kind TEXT NOT NULL CHECK (kind IN ('waiting', 'queen')),
             notice_id TEXT CHECK (notice_id IS NULL OR length(notice_id) = 36),
             written_at INTEGER NOT NULL,
             PRIMARY KEY (morning, kind)
         );",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// The latest end of Night Watch at or before `at`.
fn last_morning(clock: &NightWatchConfiguration, at: i64) -> Result<i64, TaskStoreError> {
    // `next_end` is strictly after its argument, so start two days back and
    // step forward; a day is never longer than 25 hours, so three steps do.
    let mut morning = clock.next_end(at.saturating_sub(2 * DAY))?;
    for _ in 0..3 {
        let next = clock.next_end(morning)?;
        if next > at {
            return Ok(morning);
        }
        morning = next;
    }
    Err(TaskStoreError::IntegrityFailure(
        "the Night Watch clock skipped a morning".into(),
    ))
}

/// How long something has waited, in whole days, at least one.
fn days(since: i64, at: i64) -> String {
    match (at.saturating_sub(since) / DAY).max(1) {
        1 => "1 day".to_owned(),
        days => format!("{days} days"),
    }
}

/// `lines` under `head`, at most `items` of them and cut to `most` bytes,
/// naming how many were left out and where to find them.
fn body(head: &str, lines: &[String], rest_where: &str, items: usize, most: usize) -> String {
    let mut text = head.to_owned();
    let mut shown = 0;
    for line in lines.iter().take(items) {
        // Room for the line, its break and the closing count.
        if text.len() + line.len() + 200 > most {
            break;
        }
        text.push('\n');
        text.push_str(line);
        shown += 1;
    }
    if shown < lines.len() {
        let _ = write!(text, "\n\n…and {} more {rest_where}.", lines.len() - shown);
    }
    text
}

fn title(text: &str) -> String {
    text.chars().take(NOTICE_TITLE_MAX_CHARS).collect()
}

/// What waited on the operator: what still does after a day; the prompts
/// nobody answered since the morning before, which Swarm answered no (ADR
/// 0275); and the parked work their answers put back in the queue, which
/// Swarm used to ask about (ADR 0281). `None` when there is none of it.
fn waiting_notice(
    tx: &Transaction<'_>,
    waits: &[OperatorWait],
    previous: i64,
    morning: i64,
) -> Result<Option<(String, String)>, TaskStoreError> {
    let waiting = waiting_lines(tx, waits, morning)?;
    let (unanswered, prompts) = crate::unanswered_prompts::summary_lines(tx, previous, morning)?;
    let returned = crate::parked_answers::summary_lines(tx, previous, morning)?;
    let (held_count, held) = held_release_lines(tx, morning)?;
    // Each list that is there gets an equal share of this half of the notice,
    // so one long list cannot leave the others out.
    let lists = [&waiting, &prompts, &returned, &held];
    let share = HALF / lists.iter().filter(|list| !list.is_empty()).count().max(1);
    let mut heading: Vec<String> = Vec::new();
    let mut sections: Vec<String> = Vec::new();
    if !waiting.is_empty() {
        heading.push(match waiting.len() {
            1 => "1 thing has waited on you a day or more".to_owned(),
            count => format!("{count} things have waited on you a day or more"),
        });
        sections.push(body(
            "## Waiting on you\n\nOldest first. Answer each in Needs you.\n",
            &waiting,
            "in Needs you",
            MAX_ITEMS,
            share,
        ));
    }
    if !prompts.is_empty() {
        let said_no = match unanswered {
            1 => "Swarm answered no to 1 prompt".to_owned(),
            count => format!("Swarm answered no to {count} prompts"),
        };
        heading.push(if waiting.is_empty() && returned.is_empty() {
            format!("{said_no} nobody answered")
        } else {
            said_no
        });
        sections.push(body(
            "## Prompts nobody answered\n\nAfter 30 minutes Swarm answered no, and the worker \
             went on without it.\n",
            &prompts,
            "in task history",
            MAX_ITEMS,
            share,
        ));
    }
    if !returned.is_empty() {
        heading.push(match returned.len() {
            1 => "1 task is back in the queue".to_owned(),
            count => format!("{count} tasks are back in the queue"),
        });
        sections.push(body(
            "## Back in the queue\n\nYou answered the card each had stopped on.\n",
            &returned,
            "in task history",
            MAX_ITEMS,
            share,
        ));
    }
    if !held.is_empty() {
        heading.push(match held_count {
            1 => "1 release is held".to_owned(),
            count => format!("{count} releases are held"),
        });
        sections.push(body(
            "## Releases held\n\nEach goes out when what it waits for happens. If one should not \
             wait any longer, tell Queen.\n",
            &held,
            "on the board, in Awaiting release",
            MAX_ITEMS,
            share,
        ));
    }
    let heading = match heading.as_slice() {
        [] => return Ok(None),
        [only] => only.clone(),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    };
    Ok(Some((title(&heading), sections.join("\n\n"))))
}

/// One release held, with its title and reason already cut to a line.
struct Held {
    since: i64,
    task: String,
    waits_for: String,
    reason: String,
    dated: bool,
}

/// Every hold standing on merged work in Awaiting release at `morning`, and
/// how many there are. Oldest first, with what each waits for and for how long
/// (ADR 0303). Those waiting for the same thing share a line; one on its own
/// gives its reason, and one held to a date is always on its own.
///
/// ⚠️ A HOLD'S REASON WAS READ BY NOBODY ONCE IT WAS WRITTEN. A release held
/// until a date on an operator's budget ruling stood after they raised the
/// budget, until someone happened to look. Only holds on parked work are
/// listed: a row on a task that has since shipped holds nothing, and is kept
/// only for the release-wait measure.
fn held_release_lines(
    tx: &Transaction<'_>,
    morning: i64,
) -> Result<(usize, Vec<String>), TaskStoreError> {
    let clock = crate::night_watch::read(tx)?;
    let parked = "JOIN tasks parked ON parked.id = hold.task_id
         AND parked.state = 'awaiting_release' AND parked.removed_at IS NULL";
    let mut items: Vec<Held> = Vec::new();
    let mut add = |sql: String, what: &dyn Fn(&str, Option<i64>) -> String| {
        let rows = tx
            .prepare(&sql)?
            .query_map([morning], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (created_at, task, waits_for, until, reason) in rows {
            items.push(Held {
                since: created_at,
                task: excerpt(&task, LINE_TITLE),
                waits_for: what(&waits_for, until),
                reason: excerpt(&reason, LINE_WORDS),
                dated: until.is_some(),
            });
        }
        Ok::<_, TaskStoreError>(())
    };
    add(
        format!(
            "SELECT hold.created_at, parked.title, needed.title, NULL, hold.reason
             FROM release_holds hold {parked}
             JOIN tasks needed ON needed.id = hold.needed_id
             WHERE hold.ended_at IS NULL AND hold.created_at <= ?1"
        ),
        &|needed, _| format!("the task \"{}\"", excerpt(needed, LINE_TITLE)),
    )?;
    add(
        format!(
            "SELECT hold.created_at, parked.title, '', hold.held_until, hold.reason
             FROM release_dates hold {parked}
             WHERE hold.ended_at IS NULL AND hold.created_at <= ?1"
        ),
        &|_, until| until.map_or_else(|| "a date".to_owned(), |at| local_time(clock.as_ref(), at)),
    )?;
    add(
        format!(
            "SELECT hold.created_at, parked.title, card.title, NULL, hold.reason
             FROM release_card_holds hold {parked}
             JOIN decision_requests card ON card.id = hold.decision_id
             WHERE hold.ended_at IS NULL AND hold.created_at <= ?1"
        ),
        &|card, _| format!("the card \"{}\" to run", excerpt(card, LINE_TITLE)),
    )?;
    items.sort_by_key(|held| held.since);
    Ok((items.len(), held_lines(items, morning)))
}

/// One line for each thing `items` wait for, in the order given.
fn held_lines(items: Vec<Held>, morning: i64) -> Vec<String> {
    let mut groups: Vec<Vec<Held>> = Vec::new();
    for held in items {
        let same = groups
            .iter_mut()
            .find(|group| !held.dated && group[0].waits_for == held.waits_for);
        match same {
            Some(group) => group.push(held),
            None => groups.push(vec![held]),
        }
    }
    groups
        .iter()
        .map(|group| {
            let oldest = &group[0];
            let age = days(oldest.since, morning);
            if let [only] = group.as_slice() {
                return format!(
                    "- \"{}\" waits for {}, held {age}. {}",
                    only.task, only.waits_for, only.reason
                );
            }
            let named: Vec<_> = group
                .iter()
                .take(MAX_HELD_TASKS)
                .map(|held| format!("\"{}\"", held.task))
                .collect();
            let more = match group.len() - named.len() {
                0 => String::new(),
                more => format!("; and {more} more"),
            };
            format!(
                "- {} wait for {}, held up to {age}: {}{more}",
                group.len(),
                oldest.waits_for,
                named.join("; ")
            )
        })
        .collect()
}

/// `at` as the operator's clock shows it, or in UTC on a Hive with no clock.
fn local_time(clock: Option<&NightWatchConfiguration>, at: i64) -> String {
    clock
        .and_then(|clock| clock.local_time(at).ok())
        .unwrap_or_else(|| swarm_domain::format_rfc3339_seconds(at))
}

/// Every card of the operator's, and every operator wait, that had waited a
/// day by `morning`, oldest first, with what each holds up (ADR 0256).
fn waiting_lines(
    tx: &Transaction<'_>,
    waits: &[OperatorWait],
    morning: i64,
) -> Result<Vec<String>, TaskStoreError> {
    let cutoff = morning - DAY;
    let mut items: Vec<(i64, String)> = Vec::new();
    let cards = tx
        .prepare(&format!(
            "SELECT d.id, d.title, d.created_at, COALESCE(asker.name, 'A worker')
             FROM decision_requests d
             LEFT JOIN worker_profiles asker ON asker.id = d.requesting_worker_id
             WHERE d.state = 'pending' AND d.created_at <= ?1 AND NOT {}
             ORDER BY d.created_at, d.id",
            crate::queen_grants::queen_card!("d")
        ))?
        .query_map([cutoff], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, card, created_at, asker) in cards {
        let held = tx
            .prepare(
                "SELECT t.title FROM task_decision_membership m JOIN tasks t ON t.id = m.task_id
                 WHERE m.decision_id = ?1 AND t.removed_at IS NULL
                   AND t.state NOT IN ('completed', 'abandoned')
                 ORDER BY t.created_at, t.id LIMIT ?2",
            )?
            .query_map(params![id, MAX_HELD_TASKS], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let holds = if held.is_empty() {
            String::new()
        } else {
            let held: Vec<_> = held.iter().map(|task| excerpt(task, LINE_TITLE)).collect();
            format!(" Holds up: {}.", held.join("; "))
        };
        items.push((
            created_at,
            format!(
                "- {}: waiting {}, from {asker}.{holds}",
                excerpt(&card, LINE_WORDS),
                days(created_at, morning)
            ),
        ));
    }
    // A wait that joined a card is listed as that card (ADR 0255).
    for wait in waits.iter().filter(|wait| {
        wait.queen_late.is_none() && wait.asked_on.is_none() && wait.waiting_since <= cutoff
    }) {
        let worker = wait.worker_name.as_deref().unwrap_or("Its worker");
        let line = match &wait.silence {
            Some(silence) => format!(
                "- No answer from {} on \"{}\": {}. Waiting {}.",
                silence.party,
                excerpt(&wait.task_title, LINE_TITLE),
                excerpt(&wait.needs, LINE_WORDS),
                days(wait.waiting_since, morning)
            ),
            None => format!(
                "- {}: waiting {}, for {worker}'s task \"{}\".",
                excerpt(&wait.needs, LINE_WORDS),
                days(wait.waiting_since, morning),
                excerpt(&wait.task_title, LINE_TITLE)
            ),
        };
        items.push((wait.waiting_since, line));
    }
    items.sort_by_key(|(since, _)| *since);
    Ok(items.into_iter().map(|(_, line)| line).collect())
}

/// Counts `sql` over the window: `?1` and `?2` are its bounds, and `?3`,
/// where the statement names it, is Queen.
fn count(
    tx: &Transaction<'_>,
    sql: &str,
    queen: &str,
    from: i64,
    to: i64,
) -> Result<i64, TaskStoreError> {
    let counted = if sql.contains("?3") {
        tx.query_row(sql, params![from, to, queen], |row| row.get(0))?
    } else {
        tx.query_row(sql, params![from, to], |row| row.get(0))?
    };
    Ok(counted)
}

/// One count in Queen's summary: what she did, the noun for one and for
/// several, what follows it, and how it is counted.
type Counted = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    String,
);

fn counted() -> [Counted; 10] {
    const ACTIVITY: &str = "SELECT count(DISTINCT task_id) FROM task_activity
         WHERE actor_id = ?3 AND occurred_at >= ?1 AND occurred_at < ?2 AND ";
    // A GO she sent twice released one thing: 187 messages carried 183 merges
    // on the first day this counted. A merge names its pull request and head,
    // so the same text is the same merge. A deploy's text is often the same
    // every time, so there only the same task's is a repeat.
    let go = |kind: &str, one: &str| {
        format!(
            "SELECT count(DISTINCT {one}) FROM queen_go_commands
             WHERE created_at >= ?1 AND created_at < ?2 AND kind = '{kind}'"
        )
    };
    [
        (
            "routed",
            "task",
            "tasks",
            "",
            format!(
                "{ACTIVITY}((kind = 'state_changed' AND from_state = 'draft' AND to_state = 'ready')
                    OR kind = 'assigned')"
            ),
        ),
        (
            "reviewed",
            "task",
            "tasks",
            "",
            format!("{ACTIVITY}kind = 'corrected' AND note LIKE 'Queen review (%'"),
        ),
        (
            "accepted",
            "task",
            "tasks",
            " for release",
            format!("{ACTIVITY}kind = 'state_changed' AND to_state = 'awaiting_release'"),
        ),
        (
            "completed",
            "task",
            "tasks",
            "",
            format!("{ACTIVITY}kind = 'state_changed' AND to_state = 'completed'"),
        ),
        (
            "abandoned",
            "task",
            "tasks",
            "",
            format!("{ACTIVITY}kind = 'state_changed' AND to_state = 'abandoned'"),
        ),
        (
            "granted",
            "command card",
            "command cards",
            "",
            "SELECT count(*) FROM decision_requests
             WHERE granted_by_queen = ?3 AND resolved_at >= ?1 AND resolved_at < ?2"
                .to_owned(),
        ),
        ("released", "merge", "merges", "", go("merge", "command")),
        (
            "released",
            "deploy",
            "deploys",
            "",
            go("deploy", "task_id || ' ' || command"),
        ),
        (
            "posted",
            "Jira update",
            "Jira updates",
            "",
            // Only what Jira took: a reply it refused is back with the
            // operator (ADR 0258).
            "SELECT count(*) FROM queen_ticket_updates posted
             JOIN jira_comment_deliveries comment ON comment.id = posted.comment_id
             WHERE posted.posted_at >= ?1 AND posted.posted_at < ?2
               AND comment.state = 'delivered'"
                .to_owned(),
        ),
        (
            "woke",
            "sleeping worker",
            "sleeping workers",
            "",
            "SELECT count(*) FROM coordinator_actions
             WHERE kind = 'wake_assigned_worker' AND state = 'completed'
               AND finished_at >= ?1 AND finished_at < ?2"
                .to_owned(),
        ),
    ]
}

/// What went wrong in Queen's day: runs that ended incomplete, wakes not
/// confirmed, and messages that did not arrive.
fn what_failed(
    tx: &Transaction<'_>,
    queen: &str,
    from: i64,
    to: i64,
) -> Result<Vec<String>, TaskStoreError> {
    let mut failures = Vec::new();
    let incomplete = count(
        tx,
        "SELECT count(*) FROM queen_run_history
         WHERE accepted_outcome = 'incomplete' AND finished_at >= ?1 AND finished_at < ?2",
        queen,
        from,
        to,
    )?;
    if incomplete > 0 {
        let runs = count(
            tx,
            "SELECT count(*) FROM queen_run_history WHERE finished_at >= ?1 AND finished_at < ?2",
            queen,
            from,
            to,
        )?;
        failures.push(format!(
            "- {incomplete} of her {runs} runs ended with work still on her list."
        ));
    }
    let unsure_wakes = count(
        tx,
        "SELECT count(*) FROM coordinator_actions
         WHERE kind = 'wake_assigned_worker' AND state = 'uncertain'
           AND updated_at >= ?1 AND updated_at < ?2",
        queen,
        from,
        to,
    )?;
    if unsure_wakes > 0 {
        failures.push(format!(
            "- {unsure_wakes} {} not confirmed to have started.",
            if unsure_wakes == 1 {
                "wake was"
            } else {
                "wakes were"
            }
        ));
    }
    let undelivered = tx
        .prepare(
            "SELECT t.title, delivery.state, COALESCE(delivery.resolution_reason, '')
             FROM task_messages message
             JOIN task_message_deliveries delivery ON delivery.message_id = message.id
             JOIN tasks t ON t.id = message.task_id
             WHERE message.sender = 'queen' AND delivery.state IN ('rejected', 'uncertain')
               AND delivery.updated_at >= ?1 AND delivery.updated_at < ?2
             ORDER BY delivery.updated_at, message.id",
        )?
        .query_map(params![from, to], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    failures.extend(undelivered.iter().map(|(task, state, reason)| {
        let what = if state == "rejected" {
            "was refused"
        } else {
            "may not have arrived"
        };
        let task = excerpt(task, LINE_TITLE);
        let why = excerpt(reason, LINE_WORDS);
        if why.is_empty() {
            format!("- Her message on \"{task}\" {what}.")
        } else {
            format!("- Her message on \"{task}\" {what}: {why}")
        }
    }));
    Ok(failures)
}

/// What Queen did between the two mornings, as counts, then what was undone,
/// what failed, and what she did on a named worker's word (ADR 0256, 0259,
/// 0274). `None` when there is none of it.
fn queen_part(
    tx: &Transaction<'_>,
    queen: &str,
    from: i64,
    to: i64,
) -> Result<Option<String>, TaskStoreError> {
    let mut counts = Vec::new();
    for (did, one, many, meaning, sql) in &counted() {
        let n = count(tx, sql, queen, from, to)?;
        if n > 0 {
            let what = if n == 1 { one } else { many };
            counts.push(format!("{did} {n} {what}{meaning}"));
        }
    }
    let failures = what_failed(tx, queen, from, to)?;
    let undone = crate::queen_undos::summary_lines(tx, from, to)?;
    let asked = crate::worker_word::summary_lines(tx, from, to)?;
    if counts.is_empty() && failures.is_empty() && undone.is_empty() && asked.is_empty() {
        return Ok(None);
    }
    let mut text = if counts.is_empty() {
        format!("## {QUEEN_DID}\n\nNothing she did is counted.")
    } else {
        format!("## {QUEEN_DID}\n\nQueen {}.", counts.join(", "))
    };
    for (head, list) in [
        ("Changes that broke something", &undone),
        ("What failed", &failures),
        ("Asked for through a worker you named", &asked),
    ] {
        if !list.is_empty() {
            text = body(
                &format!("{text}\n\n## {head}\n"),
                list,
                "in task history",
                MAX_QUEEN_ITEMS,
                HALF,
            );
        }
    }
    Ok(Some(text))
}

/// This morning's one notice: what waits on the operator, then what Queen did.
/// `None` when there is neither.
fn morning_notice(
    tx: &Transaction<'_>,
    waits: &[OperatorWait],
    queen: &str,
    previous: i64,
    morning: i64,
) -> Result<Option<(String, String)>, TaskStoreError> {
    let waiting = waiting_notice(tx, waits, previous, morning)?;
    let queen = queen_part(tx, queen, previous, morning)?;
    Ok(match (waiting, queen) {
        (Some((title, waiting)), Some(queen)) => Some((title, format!("{waiting}\n\n{queen}"))),
        (Some(waiting), None) => Some(waiting),
        (None, Some(queen)) => Some((title(QUEEN_DID), queen)),
        (None, None) => None,
    })
}

impl TaskStore {
    /// When the next morning notice falls due: the next end of Night Watch, or
    /// `None` on a Hive without Night Watch hours (ADR 0256).
    ///
    /// # Errors
    /// Persistence failures, or a Night Watch clock that cannot be read.
    pub fn next_daily_notices_at(&self, now: i64) -> Result<Option<i64>, TaskStoreError> {
        let connection = self.connection()?;
        crate::night_watch::read(&connection)?
            .map(|clock| clock.next_end(now))
            .transpose()
    }

    /// Posts this morning's notice if it is due and not yet posted, and marks
    /// the earlier ones read (ADR 0256, 0345). Returns how many were posted.
    ///
    /// Due from the end of Night Watch until six hours after it. A Hive with
    /// no Night Watch hours, or no Queen, posts none. A morning with nothing
    /// to say is recorded and not posted.
    ///
    /// # Errors
    /// Persistence failures, or a Night Watch clock that cannot be read.
    pub fn post_daily_notices(&self, now: i64) -> Result<u32, TaskStoreError> {
        let (morning, previous) = {
            let connection = self.connection()?;
            let Some(clock) = crate::night_watch::read(&connection)? else {
                return Ok(0);
            };
            let morning = last_morning(&clock, now)?;
            if now.saturating_sub(morning) > LATE_LIMIT {
                return Ok(0);
            }
            let written: i64 = connection.query_row(
                "SELECT count(*) FROM daily_notices WHERE morning = ?1",
                [morning],
                |row| row.get(0),
            )?;
            if written > 0 {
                return Ok(0);
            }
            (morning, last_morning(&clock, morning - 1)?)
        };
        // Read before the transaction: the store has one connection.
        let waits = self.operator_waits(now)?;
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let Some(queen) = tx
            .query_row(
                "SELECT id FROM worker_profiles WHERE role = 'queen' AND archived_at IS NULL
                 ORDER BY created_at, id LIMIT 1",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        else {
            return Ok(0);
        };
        let claimed = tx.execute(
            "INSERT OR IGNORE INTO daily_notices (morning, kind, written_at) VALUES (?1, ?2, ?3)",
            params![morning, WAITING, now],
        )?;
        if claimed == 0 {
            return Ok(0);
        }
        let mut posted = 0;
        let mut notice_id = None;
        if let Some((title, body)) = morning_notice(&tx, &waits, &queen, previous, morning)? {
            // The last one said what was true then, and this one replaces it.
            tx.execute(
                "UPDATE notices SET read_at = max(?1, posted_at)
                 WHERE read_at IS NULL AND id IN (SELECT notice_id FROM daily_notices)",
                [now],
            )?;
            let id = crate::notices::insert(&tx, &queen, &title, &body, None, now)?;
            notice_id = Some(id.to_string());
            posted = 1;
        }
        // Both kinds are settled, so a release that still posts two adds none.
        for kind in [WAITING, QUEEN] {
            tx.execute(
                "INSERT INTO daily_notices (morning, kind, notice_id, written_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(morning, kind) DO UPDATE SET notice_id = excluded.notice_id",
                params![morning, kind, notice_id, now],
            )?;
        }
        tx.commit()?;
        Ok(posted)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        DecisionRequestId, DecisionRequestKind, DecisionUrgency, ProviderKind, TaskActivityActor,
        TaskId, TaskState, WorkerId, WorkerSessionId,
    };

    use super::DAY;
    use crate::night_watch::NightWatchConfiguration;
    use crate::{NewDecisionRequest, TaskStore};

    fn at(rfc3339: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(rfc3339)
            .unwrap()
            .timestamp()
    }

    /// 07:00 in New York on a December Friday: the end of the night.
    fn morning() -> i64 {
        at("2026-12-11T12:00:00Z")
    }

    struct Hive {
        store: TaskStore,
        queen: WorkerId,
        worker: WorkerId,
        session: WorkerSessionId,
    }

    fn hive(nights: bool) -> Hive {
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
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker, session).unwrap();
        if nights {
            store
                .set_night_watch_configuration(
                    &NightWatchConfiguration::new(true, "America/New_York", 22 * 60, 7 * 60)
                        .unwrap(),
                )
                .unwrap();
        }
        Hive {
            store,
            queen,
            worker,
            session,
        }
    }

    fn sql(store: &TaskStore, statement: &str, params: impl rusqlite::Params) {
        store
            .connection()
            .unwrap()
            .execute(statement, params)
            .unwrap();
    }

    fn working(hive: &Hive, title: &str) -> TaskId {
        let task = hive.store.create_task(title, "/workspace/shop").unwrap().id;
        hive.store.transition_task(task, TaskState::Ready).unwrap();
        hive.store.assign_task(task, hive.session).unwrap();
        hive.store.transition_task(task, TaskState::Active).unwrap();
        task
    }

    fn card(hive: &Hive, task: Option<TaskId>, title: &str, filed: i64) -> DecisionRequestId {
        let actions = ["Use the first".to_owned()];
        let id = hive
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: hive.worker,
                task_id: task,
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title,
                summary: "Pick one.",
                reason: "The worker cannot go on without it.",
                risk: "",
                evidence: "",
                suggested_action: "Use the first",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap()
            .id;
        sql(
            &hive.store,
            "UPDATE decision_requests SET created_at = ?2 WHERE id = ?1",
            rusqlite::params![id.to_string(), filed],
        );
        id
    }

    /// Every notice on the page, oldest first, as (title, body).
    fn notices(store: &TaskStore) -> Vec<(String, String)> {
        let mut notices: Vec<_> = store
            .notices(morning() + 3 * DAY, 200)
            .unwrap()
            .notices
            .into_iter()
            .map(|notice| (notice.posted_at, notice.title, notice.body))
            .collect();
        notices.sort_by_key(|(posted_at, _, _)| *posted_at);
        notices
            .into_iter()
            .map(|(_, title, body)| (title, body))
            .collect()
    }

    #[test]
    fn each_morning_lists_once_what_has_waited_on_the_operator_a_day() {
        let hive = hive(true);
        let vendor = working(&hive, "Vendor contract");
        hive.store
            .transition_task_with_note(
                vendor,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: Sign the vendor contract",
            )
            .unwrap();
        let checkout = working(&hive, "Checkout rework");
        card(
            &hive,
            Some(checkout),
            "Which payment provider?",
            morning() - 2 * DAY - 3600,
        );
        card(&hive, None, "Rename the shop?", morning() - 3 * 3600);
        // A command card Queen may grant is hers until she hands it on.
        hive.store
            .set_queen_grants(true, morning() - 3 * DAY)
            .unwrap();
        let held = card(&hive, None, "Run the backup once", morning() - 2 * DAY);
        sql(
            &hive.store,
            "UPDATE decision_requests SET requested_command = 'scripts/backup.sh',
                 operator_reasons = '[]' WHERE id = ?1",
            [held.to_string()],
        );
        sql(
            &hive.store,
            "UPDATE task_waits SET created_at = ?2 WHERE task_id = ?1",
            rusqlite::params![vendor.to_string(), morning() - DAY - 60],
        );
        assert_eq!(
            hive.store.next_daily_notices_at(morning() - 60).unwrap(),
            Some(morning()),
            "the pass is woken at the end of the night"
        );

        assert_eq!(hive.store.post_daily_notices(morning() - 60).unwrap(), 0);
        assert_eq!(
            hive.store.post_daily_notices(morning() + 60).unwrap(),
            1,
            "Queen did nothing, so only the list is posted"
        );
        let posted = notices(&hive.store);
        assert_eq!(posted.len(), 1);
        let (title, body) = &posted[0];
        assert_eq!(title, "2 things have waited on you a day or more");
        let payment = body.find("Which payment provider?").expect(body);
        let contract = body.find("Sign the vendor contract").expect(body);
        assert!(payment < contract, "oldest first: {body}");
        assert!(
            body.contains("waiting 2 days, from Shop. Holds up: Checkout rework."),
            "{body}"
        );
        assert!(
            body.contains("waiting 1 day, for Shop's task \"Vendor contract\""),
            "{body}"
        );
        assert!(!body.contains("Rename the shop?"), "under a day: {body}");
        assert!(
            !body.contains("Run the backup once"),
            "Queen holds it: {body}"
        );

        assert_eq!(hive.store.post_daily_notices(morning() + 120).unwrap(), 0);
        assert_eq!(notices(&hive.store).len(), 1, "posted once a morning");

        assert_eq!(
            hive.store.post_daily_notices(morning() + DAY + 60).unwrap(),
            1
        );
        let next = notices(&hive.store);
        assert_eq!(next[1].0, "3 things have waited on you a day or more");
        assert!(next[1].1.contains("Rename the shop?"), "{}", next[1].1);

        assert_eq!(
            hive.store
                .post_daily_notices(morning() + 2 * DAY + 7 * 3600)
                .unwrap(),
            0,
            "a morning missed by more than six hours is skipped, not posted late"
        );
        assert_eq!(notices(&hive.store).len(), 2);
    }

    /// Reports that this worker's prompt went unanswered at `at`.
    fn unanswered(hive: &Hive, tool: &str, at: i64) {
        hive.store
            .record_unanswered_prompt(
                &crate::UnansweredPrompt {
                    id: swarm_domain::PromptAnswerId::new(),
                    worker_id: hive.worker,
                    tool,
                    asked_at: at - 1_800,
                },
                at,
            )
            .unwrap();
    }

    /// ADR 0275: each no Swarm gave since the morning before is in the notice,
    /// on a day nothing else waited too.
    /// ⚠️ A release held until a date on an operator's budget ruling stood
    /// after they raised the budget, until someone happened to look (ADR
    /// 0303). Each morning lists every hold standing on parked work, with what
    /// it waits for, its age and its reason. A hold on work that has shipped
    /// holds nothing and is not listed, nor one made after the morning.
    #[test]
    fn each_morning_lists_every_release_held_with_its_reason() {
        let hive = hive(true);
        let parked = |title: &str| {
            let task = working(&hive, title);
            for state in [TaskState::Review, TaskState::AwaitingRelease] {
                hive.store.transition_task(task, state).unwrap();
            }
            task
        };
        let pins = parked("Pin the actions");
        let links = parked("Admin preview links");
        let shipped = parked("Shipped work");
        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            hive.store.transition_task(shipped, state).unwrap();
        }
        let late = parked("Late hold");
        let route = hive
            .store
            .create_task("Platform route", "/workspace/platform")
            .unwrap()
            .id;
        hive.store.transition_task(route, TaskState::Ready).unwrap();
        let hold = |task: TaskId, reason: &str, made: i64| {
            sql(
                &hive.store,
                "INSERT INTO release_holds (task_id, needed_id, whole_release, reason,
                     actor_kind, created_at) VALUES (?1, ?2, 0, ?3, 'operator', ?4)",
                rusqlite::params![task.to_string(), route.to_string(), reason, made],
            );
        };
        hold(links, "Its button calls the route.", morning() - 2 * DAY);
        hold(shipped, "Shipped since.", morning() - 5 * DAY);
        hold(late, "Made after the morning.", morning() + 60);
        sql(
            &hive.store,
            "INSERT INTO release_dates (task_id, held_until, reason, actor_kind, created_at)
             VALUES (?1, ?2, 'Actions budget stays $500.', 'operator', ?3)",
            rusqlite::params![
                pins.to_string(),
                at("2026-12-23T00:00:00Z"),
                morning() - 3 * DAY
            ],
        );

        assert_eq!(hive.store.post_daily_notices(morning() + 120).unwrap(), 1);
        let posted = notices(&hive.store);
        let (title, body) = &posted[0];
        assert_eq!(title, "2 releases are held");
        let pinned = body
            .find(
                "- \"Pin the actions\" waits for Dec 22, 7:00 PM, held 3 days. \
                 Actions budget stays $500.",
            )
            .expect(body);
        let linked = body
            .find(
                "- \"Admin preview links\" waits for the task \"Platform route\", held 2 days. \
                 Its button calls the route.",
            )
            .expect(body);
        assert!(pinned < linked, "oldest first: {body}");
        assert!(!body.contains("Shipped"), "{body}");
        assert!(!body.contains("Late hold"), "{body}");
    }

    /// ADR 0346: five of the seven holds listed on 2026-12-29 waited for one
    /// card, each repeating it in full.
    #[test]
    fn holds_waiting_for_the_same_thing_share_a_line() {
        let hive = hive(true);
        let route = hive
            .store
            .create_task("Platform route", "/workspace/platform")
            .unwrap()
            .id;
        for (index, title) in ["Oldest", "Second", "Third", "Fourth"].iter().enumerate() {
            let task = working(&hive, title);
            for state in [TaskState::Review, TaskState::AwaitingRelease] {
                hive.store.transition_task(task, state).unwrap();
            }
            sql(
                &hive.store,
                "INSERT INTO release_holds (task_id, needed_id, whole_release, reason,
                     actor_kind, created_at) VALUES (?1, ?2, 0, 'It calls the route.',
                     'operator', ?3)",
                rusqlite::params![
                    task.to_string(),
                    route.to_string(),
                    morning() - 3 * DAY + i64::try_from(index).unwrap()
                ],
            );
        }
        hive.store.post_daily_notices(morning() + 60).unwrap();
        let (title, body) = notices(&hive.store).remove(0);
        assert_eq!(title, "4 releases are held", "each is counted");
        assert!(
            body.ends_with(
                "- 4 wait for the task \"Platform route\", held up to 3 days: \"Oldest\"; \
                 \"Second\"; \"Third\"; and 1 more"
            ),
            "{body}"
        );
    }

    #[test]
    fn each_morning_lists_the_prompts_swarm_answered_no() {
        let hive = hive(true);
        unanswered(&hive, "Bash", morning() - DAY - 60);
        unanswered(&hive, "Artifact (list)", morning() - 8 * 3600);
        working(&hive, "Checkout rework");
        unanswered(&hive, "Artifact (read)", morning() - 7 * 3600);
        unanswered(&hive, "Artifact (read)", morning() - 6 * 3600);

        hive.store.post_daily_notices(morning() + 60).unwrap();
        let (title, body) = notices(&hive.store).remove(0);
        assert_eq!(title, "Swarm answered no to 3 prompts nobody answered");
        assert!(body.contains("- Shop: Artifact (list).\n"), "{body}");
        assert!(
            body.contains("- Shop: Artifact (read), 2 times, on \"Checkout rework\"."),
            "{body}"
        );
        assert!(!body.contains("Bash"), "that was the day before: {body}");
        assert!(!body.contains("Needs you"), "nothing else waits: {body}");

        unanswered(&hive, "Bash", morning() + 3600);
        card(&hive, None, "Rename the shop?", morning() - 3600);
        hive.store.post_daily_notices(morning() + DAY + 60).unwrap();
        let (title, body) = notices(&hive.store).pop().unwrap();
        assert_eq!(
            title,
            "1 thing has waited on you a day or more, and Swarm answered no to 1 prompt"
        );
        let card = body.find("Rename the shop?").expect(&body);
        let prompt = body.find("- Shop: Bash, on").expect(&body);
        assert!(card < prompt, "{body}");
    }

    /// ADR 0281: the operator chose "Return it to the queue, tell me", so the
    /// notice names each task their answer put back and the card they answered.
    #[test]
    fn each_morning_lists_the_work_an_answer_put_back_in_the_queue() {
        let hive = hive(true);
        let returned = |title: &str, card_title: &str, at: i64| {
            let task = working(&hive, title);
            let asked = card(&hive, Some(task), card_title, at - 3600);
            hive.store
                .transition_task_with_note(
                    task,
                    TaskState::Blocked,
                    "Waiting on: Queen\nNeeds: a go for the second half",
                )
                .unwrap();
            let answered = hive
                .store
                .resolve_decision_request(asked, "Use the first", "", "test")
                .unwrap();
            hive.store
                .transition_task_with_note(
                    task,
                    TaskState::Ready,
                    &TaskStore::returned_by_an_answer_note(&answered),
                )
                .unwrap();
            sql(
                &hive.store,
                "UPDATE task_activity SET occurred_at = ?2
                 WHERE task_id = ?1 AND from_state = 'blocked'",
                rusqlite::params![task.to_string(), at],
            );
        };
        returned("Older work", "An older question?", morning() - DAY - 60);
        returned("Checkout rework", "Which provider?", morning() - 8 * 3600);

        hive.store.post_daily_notices(morning() + 60).unwrap();
        let (title, body) = notices(&hive.store).remove(0);
        assert_eq!(title, "1 task is back in the queue");
        assert!(
            body.contains("- Checkout rework: you answered \"Which provider?\"."),
            "{body}"
        );
        assert!(!body.contains("Older work"), "told already: {body}");

        // A day with all three says each in turn.
        unanswered(&hive, "Bash", morning() + 3600);
        card(&hive, None, "Rename the shop?", morning() - 3600);
        returned("The menu", "Which menu?", morning() + 2 * 3600);
        hive.store.post_daily_notices(morning() + DAY + 60).unwrap();
        let (title, body) = notices(&hive.store).pop().unwrap();
        assert_eq!(
            title,
            "1 thing has waited on you a day or more, Swarm answered no to 1 prompt, and 1 task \
             is back in the queue"
        );
        let at = |text: &str| body.find(text).expect(&body);
        assert!(
            at("Rename the shop?") < at("- Shop: Bash")
                && at("- Shop: Bash") < at("- The menu: you answered \"Which menu?\"."),
            "{body}"
        );
    }

    /// Three long lists share one notice, which is refused whole when it is
    /// over its limit: each says how many it left out.
    #[test]
    fn long_lists_share_one_notice() {
        use super::{NOTICE_BODY_MAX_BYTES, body};
        let line = format!("- {}", "é".repeat(230));
        let lines = vec![line; 60];
        let share = NOTICE_BODY_MAX_BYTES / 3;
        let one = body("Head.\n", &lines, "in task history", 10, share);
        assert!(one.ends_with("more in task history."), "{one}");
        assert!([one.as_str(); 3].join("\n\n").len() <= NOTICE_BODY_MAX_BYTES);
    }

    /// The same merge sent twice is one. The same deploy text sent twice on
    /// one task is one, and on another task it is another deploy.
    fn gos(hive: &Hive, shipped: TaskId) {
        let second = hive
            .store
            .create_task("Ship the contact page", "/workspace/shop")
            .unwrap()
            .id;
        for (message, task, command, kind) in [
            ("1", shipped, "gh pr merge 7 --squash", "merge"),
            ("2", shipped, "gh pr merge 7 --squash", "merge"),
            ("3", shipped, "gh workflow run deploy.yml", "deploy"),
            ("4", shipped, "gh workflow run deploy.yml", "deploy"),
            ("5", second, "gh workflow run deploy.yml", "deploy"),
        ] {
            let message = format!("01a20000-0000-7000-8000-00000000010{message}");
            sql(
                &hive.store,
                "INSERT INTO task_messages (id, task_id, sender, recipient, body, created_at)
                 VALUES (?1, ?2, 'queen', 'worker', 'GO.', ?3)",
                rusqlite::params![message, task.to_string(), morning() - 7200],
            );
            sql(
                &hive.store,
                "INSERT INTO queen_go_commands
                     (message_id, task_id, worker_id, session_id, command, kind, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    message,
                    task.to_string(),
                    hive.worker.to_string(),
                    hive.session.to_string(),
                    command,
                    kind,
                    morning() - 7200
                ],
            );
        }
    }

    /// Queen's GOs, her messages on a task (one delivered, one
    /// refused) and a worker's refused one, two wakes and their doubt, and
    /// her runs, around the window that ends at the morning.
    fn failures_and_releases(hive: &Hive) {
        let shipped = working(hive, "Ship the sale page");
        for (id, sender, state, reason) in [
            (
                "01a20000-0000-7000-8000-000000000001",
                "queen",
                "delivered",
                "",
            ),
            (
                "01a20000-0000-7000-8000-000000000002",
                "queen",
                "rejected",
                "the worker's session had exited",
            ),
            (
                "01a20000-0000-7000-8000-000000000003",
                "worker",
                "rejected",
                "not hers",
            ),
        ] {
            sql(
                &hive.store,
                "INSERT INTO task_messages (id, task_id, sender, recipient, body, created_at)
                 VALUES (?1, ?2, ?3, CASE WHEN ?3 = 'queen' THEN 'worker' ELSE 'queen' END,
                         'Go ahead.', ?4)",
                rusqlite::params![id, shipped.to_string(), sender, morning() - 7200],
            );
            sql(
                &hive.store,
                "INSERT OR REPLACE INTO task_message_deliveries
                     (message_id, state, updated_at, resolution_reason)
                 VALUES (?1, ?2, ?3, NULLIF(?4, ''))",
                rusqlite::params![id, state, morning() - 7000, reason],
            );
        }
        gos(hive, shipped);
        for (key, state, finished) in [
            ("wake-1", "completed", morning() - 1800),
            ("wake-2", "completed", morning() - DAY - 60),
            ("wake-3", "uncertain", morning() - 1500),
        ] {
            sql(
                &hive.store,
                "INSERT INTO coordinator_actions
                     (id, idempotency_key, kind, worker_id, task_id, state, reason, finished_at,
                      updated_at)
                 VALUES (?1, ?1, 'wake_assigned_worker', ?2, ?3, ?4, 'queued work', ?5, ?5)",
                rusqlite::params![
                    key,
                    hive.worker.to_string(),
                    shipped.to_string(),
                    state,
                    finished
                ],
            );
        }
        for (run, outcome, finished) in [
            ("run-1", "incomplete", morning() - 600),
            ("run-2", "incomplete", morning() - 900),
            ("run-3", "completed", morning() - 1200),
            ("run-4", "incomplete", morning() - DAY - 60),
        ] {
            sql(
                &hive.store,
                "INSERT INTO queen_run_history
                     (run_id, trigger, finished_at, attempts, initial_actionable_count,
                      requested_outcome, accepted_outcome)
                 VALUES (?1, 'actionable_work', ?2, 1, 1, ?3, ?3)",
                rusqlite::params![run, finished, outcome],
            );
        }
    }

    fn undos_and_ticket_updates(hive: &Hive, task: TaskId) {
        sql(
            &hive.store,
            "INSERT INTO queen_undos (task_id, worker_id, undone, report, reported_at)
             VALUES (?1, ?2, 1, 'the last slot serves again', ?3)",
            rusqlite::params![task.to_string(), hive.worker.to_string(), morning() - 3600],
        );
        for (id, state) in [("taken", "delivered"), ("refused", "conflict")] {
            sql(
                &hive.store,
                "INSERT INTO jira_comment_deliveries (id, task_id, body, state)
                 VALUES (?1, ?2, 'It is fixed.', ?3)",
                rusqlite::params![id, task.to_string(), state],
            );
            sql(
                &hive.store,
                "INSERT INTO queen_ticket_updates (comment_id, task_id, kind, checked, posted_at)
                 VALUES (?1, ?2, 'done', 'Read it.', ?3)",
                rusqlite::params![id, task.to_string(), morning() - 3600],
            );
        }
    }

    /// Done Blocked work Queen completes on its evidence is counted in her
    /// morning summary as Completed, not Abandoned (ADR 0311).
    #[test]
    fn queen_s_summary_counts_blocked_work_she_completed_as_completed() {
        let hive = hive(true);
        let done = working(&hive, "Write the staging fixtures");
        hive.store
            .transition_task(done, TaskState::Blocked)
            .unwrap();
        hive.store
            .record_task_commits(
                done,
                "/workspace/shop",
                swarm_domain::CommitRepositoryState::Read,
                &[],
                morning() - 7_200,
            )
            .unwrap();
        hive.store
            .claim_completion_exemption(
                done,
                "A data write: it ran and read back 2/2.",
                Some(hive.worker),
                morning() - 7_200,
            )
            .unwrap();
        hive.store
            .approve_completion_exemption(done, "queen", "Read its cards.", morning() - 7_200)
            .unwrap();
        hive.store
            .transition_task_with_note_as(
                done,
                TaskState::Completed,
                "The write ran and read back 2/2.",
                &TaskActivityActor::worker(hive.queen),
            )
            .unwrap();
        sql(
            &hive.store,
            "UPDATE task_activity SET occurred_at = ?2 WHERE task_id = ?1",
            rusqlite::params![done.to_string(), morning() - 3_600],
        );

        hive.store.post_daily_notices(morning() + 60).unwrap();
        let (_, body) = notices(&hive.store)
            .into_iter()
            .find(|(title, _)| title == "What Queen did since yesterday morning")
            .expect("her summary is posted");
        assert!(
            body.lines().any(|line| line == "Queen completed 1 task."),
            "{body}"
        );
        assert!(!body.contains("abandoned"), "{body}");
    }

    #[test]
    fn queen_s_summary_counts_her_day_and_lists_what_failed() {
        let hive = hive(true);
        let queen = TaskActivityActor::worker(hive.queen);
        let routed = hive
            .store
            .create_task("Route me", "/workspace/shop")
            .unwrap()
            .id;
        hive.store
            .transition_task_with_note_as(routed, TaskState::Ready, "For Shop.", &queen)
            .unwrap();
        let earlier = hive
            .store
            .create_task("Routed before", "/workspace/shop")
            .unwrap()
            .id;
        hive.store
            .transition_task_with_note_as(earlier, TaskState::Ready, "For Shop.", &queen)
            .unwrap();
        let by_operator = hive
            .store
            .create_task("Operator's", "/workspace/shop")
            .unwrap()
            .id;
        hive.store
            .transition_task_with_note_as(
                by_operator,
                TaskState::Ready,
                "Mine.",
                &TaskActivityActor::operator(),
            )
            .unwrap();
        for (task, when) in [
            (routed, morning() - 3600),
            (earlier, morning() - DAY - 3600),
            (by_operator, morning() - 3600),
        ] {
            sql(
                &hive.store,
                "UPDATE task_activity SET occurred_at = ?2 WHERE task_id = ?1",
                rusqlite::params![task.to_string(), when],
            );
        }
        failures_and_releases(&hive);
        undos_and_ticket_updates(&hive, routed);

        assert_eq!(hive.store.post_daily_notices(morning() + 60).unwrap(), 1);
        let posted = notices(&hive.store);
        assert_eq!(posted.len(), 1, "nothing waited a day, so no list");
        let (title, body) = &posted[0];
        assert_eq!(title, "What Queen did since yesterday morning");
        assert!(
            body.contains(
                "Queen routed 1 task, released 1 merge, released 2 deploys, posted 1 Jira update, \
                 woke 1 sleeping worker.\n"
            ),
            "hers only, since yesterday's morning; the update Jira refused is not counted, and \
             two tasks with one deploy text are two deploys: {body}"
        );
        assert!(
            body.contains(
                "## Changes that broke something\n\n- \"Route me\" was undone: the last slot \
                 serves again"
            ),
            "{body}"
        );
        assert!(body.contains("## What failed\n"), "{body}");
        assert!(
            body.contains("- 1 wake was not confirmed to have started."),
            "{body}"
        );
        assert!(
            body.contains("- 2 of her 3 runs ended with work still on her list."),
            "{body}"
        );
        assert!(
            body.contains(
                "- Her message on \"Ship the sale page\" was refused: the worker's session had exited"
            ),
            "{body}"
        );
        assert!(
            !body.contains("not hers"),
            "a worker's message is not hers: {body}"
        );
    }

    #[test]
    fn a_wait_that_joined_a_card_is_listed_once_as_its_card() {
        let hive = hive(true);
        let courier = working(&hive, "Courier switch");
        hive.store
            .transition_task_with_note(
                courier,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: Choose the courier",
            )
            .unwrap();
        sql(
            &hive.store,
            "UPDATE task_waits SET created_at = ?2 WHERE task_id = ?1",
            rusqlite::params![courier.to_string(), morning() - 2 * DAY],
        );
        card(
            &hive,
            Some(courier),
            "Which courier?",
            morning() - 2 * DAY + 60,
        );

        assert_eq!(hive.store.post_daily_notices(morning() + 60).unwrap(), 1);
        let posted = notices(&hive.store);
        let (title, body) = &posted[0];
        assert_eq!(title, "1 thing has waited on you a day or more");
        assert!(
            body.contains("Which courier?") && body.contains("Holds up: Courier switch."),
            "{body}"
        );
        assert!(!body.contains("Choose the courier"), "listed twice: {body}");
    }

    /// Queen routes one task an hour before `before`.
    fn routes(hive: &Hive, title: &str, before: i64) {
        let task = hive.store.create_task(title, "/workspace/shop").unwrap().id;
        hive.store
            .transition_task_with_note_as(
                task,
                TaskState::Ready,
                "For Shop.",
                &TaskActivityActor::worker(hive.queen),
            )
            .unwrap();
        sql(
            &hive.store,
            "UPDATE task_activity SET occurred_at = ?2 WHERE task_id = ?1",
            rusqlite::params![task.to_string(), before - 3600],
        );
    }

    /// ADR 0345: the operator let days of two notices a morning pile up unread.
    #[test]
    fn a_morning_is_one_notice_and_marks_the_one_before_it_read() {
        let hive = hive(true);
        card(&hive, None, "Which courier?", morning() - 2 * DAY);
        routes(&hive, "Route me", morning());
        let own = hive
            .store
            .post_notice(hive.worker, "Proofing digest", "Two.", None, morning())
            .unwrap()
            .unwrap();

        assert_eq!(hive.store.post_daily_notices(morning() + 60).unwrap(), 1);
        let (title, body) = notices(&hive.store).pop().unwrap();
        assert_eq!(title, "1 thing has waited on you a day or more");
        let asked = body.find("Which courier?").expect(&body);
        let did = body
            .find("What Queen did since yesterday morning")
            .expect(&body);
        assert!(asked < did && did < body.find("Queen routed 1 task.").expect(&body));

        // A morning with nothing new still lists the card, so it replaces it.
        assert_eq!(
            hive.store.post_daily_notices(morning() + DAY + 60).unwrap(),
            1
        );
        let list = hive.store.notices(morning() + DAY + 60, 10).unwrap();
        assert_eq!(list.unread_count, 2, "today's, and the worker's own");
        assert_eq!(list.notices[0].read_at, None);
        assert_eq!(list.notices[1].read_at, Some(morning() + DAY + 60));
        assert_eq!((list.notices[2].id, list.notices[2].read_at), (own, None));
    }

    #[test]
    fn a_morning_another_pass_claimed_is_not_posted_again() {
        let hive = hive(true);
        card(&hive, None, "Which courier?", morning() - 2 * DAY);
        sql(
            &hive.store,
            "INSERT INTO daily_notices (morning, kind, written_at) VALUES (?1, 'waiting', ?2)",
            [morning(), morning() + 30],
        );
        assert_eq!(hive.store.post_daily_notices(morning() + 60).unwrap(), 0);
        assert!(notices(&hive.store).is_empty());
    }

    #[test]
    fn nothing_is_posted_without_night_watch_hours_or_with_nothing_to_say() {
        let quiet = hive(true);
        assert_eq!(quiet.store.post_daily_notices(morning() + 60).unwrap(), 0);
        assert!(
            notices(&quiet.store).is_empty(),
            "an empty list is not posted"
        );
        card(&quiet, None, "Late arrival", morning() - 2 * DAY);
        assert_eq!(
            quiet.store.post_daily_notices(morning() + 120).unwrap(),
            0,
            "the morning was settled at its first pass"
        );

        let unset = hive(false);
        card(&unset, None, "Old question", morning() - 3 * DAY);
        assert_eq!(unset.store.next_daily_notices_at(morning()).unwrap(), None);
        assert_eq!(unset.store.post_daily_notices(morning() + 60).unwrap(), 0);
        assert!(notices(&unset.store).is_empty());
    }
}
