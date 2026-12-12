//! Which Ready task goes first (ADR 0262, ADR 0263).
//!
//! One ranking, read by every hand-out and by the board. A task stands by the
//! best of its own standing and that of every open task waiting on it, so a
//! low task that holds up high work goes as high work, and one that holds up
//! work due on Friday is due on Friday. A release that waits for a task lends
//! it every merged task it would carry (ADR 0280). Waiting raises it: each two
//! days in Ready is one step up, and the step above high is taken oldest first,
//! so no steady arrival of important work can hold a task back for good.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

use serde::{Deserialize, Serialize};

use crate::{TaskDueDate, TaskId, TaskImpact, TaskPriority};

/// How long in Ready raises a task one step.
pub const READY_STEP_SECONDS: i64 = 2 * 24 * 60 * 60;

/// How many days before its due date a task counts as due soon.
pub const DUE_SOON_DAYS: u32 = 7;

/// The steps of the ranking, first to last.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadyTier {
    /// Somebody put it first.
    Placed,
    /// Urgent, broken for people now, or a security risk.
    Urgent,
    /// Due within [`DUE_SOON_DAYS`], or overdue. The nearest date goes first.
    DueSoon,
    /// Raised past high by waiting alone. Taken oldest first.
    WaitedTooLong,
    High,
    Normal,
    Low,
}

impl ReadyTier {
    const fn of(priority: TaskPriority) -> Self {
        match priority {
            TaskPriority::Urgent => Self::Urgent,
            TaskPriority::High => Self::High,
            TaskPriority::Normal => Self::Normal,
            TaskPriority::Low => Self::Low,
        }
    }

    /// One step up for waiting, which never outranks due, urgent or placed
    /// work.
    const fn raised(self) -> Self {
        match self {
            Self::Low => Self::Normal,
            Self::Normal => Self::High,
            Self::High => Self::WaitedTooLong,
            other => other,
        }
    }
}

/// Who put a task first. The operator's placing goes before Queen's.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadyPlacedBy {
    Operator,
    Queen,
}

impl ReadyPlacedBy {
    const fn name(self) -> &'static str {
        match self {
            Self::Operator => "the operator",
            Self::Queen => "Queen",
        }
    }
}

/// A placing: who, and its sequence. The latest goes first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReadyPlacing {
    pub by: ReadyPlacedBy,
    pub sequence: i64,
}

/// An open task as the ranking reads it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RankedWork {
    pub id: TaskId,
    pub priority: TaskPriority,
    pub due_on: Option<TaskDueDate>,
    pub impact: Option<TaskImpact>,
    pub placing: Option<ReadyPlacing>,
    /// Set while the task is Ready and could start now. Only those get a
    /// place: the others still lend their standing to what they wait on.
    pub ready: Option<ReadyEntry>,
    /// Whether it is finished and in a release that waits (ADR 0280). Nothing
    /// is left to do on it, so it only lends its standing.
    pub awaiting_release: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadyEntry {
    pub since: i64,
    /// The queue it is handed out from: a repository's shared work, or one
    /// worker's own. `None` while nobody can be handed it.
    pub queue: Option<String>,
}

/// When the ranking is made. The days are the operator's own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RankedAt {
    pub now: i64,
    pub today: TaskDueDate,
    /// The last day that counts as soon: [`DUE_SOON_DAYS`] after today.
    pub soon: TaskDueDate,
}

/// Where a Ready task stands, and why.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReadyPlace {
    /// Its place among all Ready work, from 1.
    pub place: u32,
    /// Its place in the queue it is handed out from, from 1.
    pub queue_place: u32,
    pub tier: ReadyTier,
    /// How many open tasks wait on it, through any chain.
    pub frees: u32,
    /// Who placed this task itself, when somebody did.
    pub placed_by: Option<ReadyPlacedBy>,
    pub reason: String,
}

/// Every Ready task that can start, first to last.
///
/// `waits` holds a pair for each open task waiting on another: the waiting
/// task, then the one it waits on. Links through tasks that are not in `open`
/// lend nothing.
#[must_use]
pub fn rank_ready_work(
    open: &[RankedWork],
    waits: &[(TaskId, TaskId)],
    at: RankedAt,
) -> Vec<(TaskId, ReadyPlace)> {
    let by_id: HashMap<TaskId, &RankedWork> = open.iter().map(|work| (work.id, work)).collect();
    let mut waiting_on: HashMap<TaskId, Vec<TaskId>> = HashMap::new();
    for (waiting, needed) in waits {
        waiting_on.entry(*needed).or_default().push(*waiting);
    }
    let mut standings: Vec<Standing<'_>> = open
        .iter()
        .filter_map(|work| {
            let entry = work.ready.as_ref()?;
            let waiting = everyone_waiting(work.id, &waiting_on, &by_id);
            Some(Standing::of(work, entry, &waiting, at))
        })
        .collect();
    standings.sort_by_key(Standing::key);
    let mut taken: HashMap<&str, u32> = HashMap::new();
    standings
        .iter()
        .zip(1_u32..)
        .map(|(standing, place)| {
            let queue_place = standing.entry.queue.as_deref().map_or(place, |queue| {
                let count = taken.entry(queue).or_insert(0);
                *count += 1;
                *count
            });
            (
                standing.work.id,
                ReadyPlace {
                    place,
                    queue_place,
                    tier: standing.tier,
                    frees: standing.frees,
                    placed_by: standing.work.placing.map(|placing| placing.by),
                    reason: standing.reason(at.today),
                },
            )
        })
        .collect()
}

/// Every open task waiting on `needed`, directly or through a chain. A task
/// met twice counts once, so a loop of links ends.
pub(crate) fn everyone_waiting<'a>(
    needed: TaskId,
    waiting_on: &HashMap<TaskId, Vec<TaskId>>,
    by_id: &HashMap<TaskId, &'a RankedWork>,
) -> Vec<&'a RankedWork> {
    let mut met = HashSet::from([needed]);
    let mut next = vec![needed];
    let mut waiting = Vec::new();
    while let Some(id) = next.pop() {
        for id in waiting_on.get(&id).into_iter().flatten() {
            let Some(work) = by_id.get(id) else { continue };
            if met.insert(*id) {
                waiting.push(*work);
                next.push(*id);
            }
        }
    }
    waiting
}

/// One task's standing, with what the sort and the reason read.
struct Standing<'a> {
    work: &'a RankedWork,
    entry: &'a ReadyEntry,
    /// The best placing among the task and everything waiting on it.
    placing: Option<ReadyPlacing>,
    /// The best priority among the task and everything waiting on it.
    priority: TaskPriority,
    /// An urgent impact among them, its own before another's.
    urgent_impact: Option<TaskImpact>,
    /// The nearest due date among them.
    due_on: Option<TaskDueDate>,
    tier: ReadyTier,
    frees: u32,
    /// How many of those are in a release that waits.
    releases: u32,
    days: i64,
}

impl<'a> Standing<'a> {
    fn of(
        work: &'a RankedWork,
        entry: &'a ReadyEntry,
        waiting: &[&RankedWork],
        at: RankedAt,
    ) -> Self {
        let standing = || waiting.iter().copied().chain([work]);
        let placing = standing()
            .filter_map(|work| work.placing)
            .min_by_key(|placing| (placing.by, std::cmp::Reverse(placing.sequence)));
        let priority = standing()
            .map(|work| work.priority)
            .min_by_key(|priority| ReadyTier::of(*priority))
            .unwrap_or(work.priority);
        let urgent_impact = [work]
            .into_iter()
            .chain(waiting.iter().copied())
            .filter_map(|work| work.impact)
            .find(|impact| impact.is_urgent());
        let due_on = standing().filter_map(|work| work.due_on).min();
        let waited = at.now.saturating_sub(entry.since).max(0);
        let tier = if placing.is_some() {
            ReadyTier::Placed
        } else if urgent_impact.is_some() || priority == TaskPriority::Urgent {
            ReadyTier::Urgent
        } else if due_on.is_some_and(|due| due <= at.soon) {
            ReadyTier::DueSoon
        } else {
            (0..(waited / READY_STEP_SECONDS).min(3))
                .fold(ReadyTier::of(priority), |tier, _| tier.raised())
        };
        Self {
            work,
            entry,
            placing,
            priority,
            urgent_impact,
            due_on,
            tier,
            frees: u32::try_from(waiting.len()).unwrap_or(u32::MAX),
            releases: u32::try_from(waiting.iter().filter(|work| work.awaiting_release).count())
                .unwrap_or(u32::MAX),
            days: waited / (24 * 60 * 60),
        }
    }

    /// Tier first. Among placed work the operator's goes first, then the
    /// latest placing. Work due soon goes by its date. Work that waited too
    /// long goes oldest first, whatever it frees, or newer work that frees more
    /// could pass it for good. Anything else goes by what it frees, then by the
    /// nearest due date, then by how long it has waited.
    #[allow(
        clippy::type_complexity,
        reason = "A sort key is read once, in order, and each part is named above"
    )]
    fn key(
        &self,
    ) -> (
        ReadyTier,
        Option<ReadyPlacedBy>,
        i64,
        Option<TaskDueDate>,
        u32,
        (bool, Option<TaskDueDate>),
        i64,
        String,
    ) {
        let sequence = self.placing.map_or(0, |placing| -placing.sequence);
        let frees = if self.tier == ReadyTier::WaitedTooLong {
            0
        } else {
            u32::MAX - self.frees
        };
        // Set on every task due soon. Elsewhere a date only breaks a tie, and
        // a task without one goes after those with.
        let soon = self.due_on.filter(|_| self.tier == ReadyTier::DueSoon);
        let due = if self.tier == ReadyTier::WaitedTooLong {
            (false, None)
        } else {
            (self.due_on.is_none(), self.due_on)
        };
        (
            self.tier,
            self.placing.map(|placing| placing.by),
            sequence,
            soon,
            frees,
            due,
            self.entry.since,
            self.work.id.to_string(),
        )
    }

    /// Why it stands there, in the words the board and the hand-over show.
    fn reason(&self, today: TaskDueDate) -> String {
        let standing = match self.tier {
            ReadyTier::Placed => self.placed_in_words(),
            ReadyTier::Urgent => self.urgent_in_words(),
            ReadyTier::DueSoon => self.due_in_words(today),
            _ => self.priority_in_words(),
        };
        let by_priority = !matches!(
            self.tier,
            ReadyTier::Placed | ReadyTier::Urgent | ReadyTier::DueSoon
        );
        let waited = if by_priority && self.tier != ReadyTier::of(self.priority) {
            format!(", Ready {} days", self.days)
        } else {
            String::new()
        };
        // Merged work is counted as the release that carries it, or one held
        // release would read as a dozen tasks nobody can start.
        let frees = match self.frees - self.releases {
            0 => String::new(),
            1 => ", 1 task waits on it".to_owned(),
            count => format!(", {count} tasks wait on it"),
        };
        let releases = match self.releases {
            0 => String::new(),
            1 => ", holds up the release of 1 task".to_owned(),
            count => format!(", holds up the release of {count} tasks"),
        };
        format!("{standing}{waited}{frees}{releases}")
    }

    fn placed_in_words(&self) -> String {
        let Some(placing) = self.placing else {
            return self.priority_in_words();
        };
        let name = placing.by.name();
        if self.work.placing == Some(placing) {
            format!("placed by {name}")
        } else {
            format!("needed by work {name} placed")
        }
    }

    fn urgent_in_words(&self) -> String {
        match self.urgent_impact {
            Some(impact) if self.work.impact == Some(impact) => impact.label().to_owned(),
            // Its own priority says it as plainly as another task's impact.
            Some(impact) if self.work.priority != TaskPriority::Urgent => {
                format!("needed by work that is {}", impact.label())
            }
            _ => self.priority_in_words(),
        }
    }

    fn due_in_words(&self, today: TaskDueDate) -> String {
        let Some(due) = self.due_on else {
            return self.priority_in_words();
        };
        let when = match due.cmp(&today) {
            Ordering::Less => format!("overdue since {}", due.label(today)),
            Ordering::Equal => "due today".to_owned(),
            Ordering::Greater => format!("due {}", due.label(today)),
        };
        if self.work.due_on == Some(due) {
            when
        } else {
            format!("needed by work {when}")
        }
    }

    fn priority_in_words(&self) -> String {
        let own = self.work.priority;
        if self.priority == own {
            format!("{own} priority")
        } else {
            format!("{own} priority, needed by {} work", self.priority)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 60 * 60;
    const NOW: i64 = 100 * DAY;

    fn ready(priority: TaskPriority, days: i64) -> RankedWork {
        RankedWork {
            id: TaskId::new(),
            priority,
            due_on: None,
            impact: None,
            placing: None,
            ready: Some(ReadyEntry {
                since: NOW - days * DAY,
                queue: Some("platform".to_owned()),
            }),
            awaiting_release: false,
        }
    }

    fn merged(priority: TaskPriority) -> RankedWork {
        RankedWork {
            awaiting_release: true,
            ..blocked(priority)
        }
    }

    fn blocked(priority: TaskPriority) -> RankedWork {
        RankedWork {
            ready: None,
            ..ready(priority, 0)
        }
    }

    fn order(open: &[&RankedWork], waits: &[(&RankedWork, &RankedWork)]) -> Vec<TaskId> {
        places(open, waits).into_iter().map(|(id, _)| id).collect()
    }

    fn places(
        open: &[&RankedWork],
        waits: &[(&RankedWork, &RankedWork)],
    ) -> Vec<(TaskId, ReadyPlace)> {
        let open: Vec<RankedWork> = open.iter().map(|work| (*work).clone()).collect();
        let waits: Vec<(TaskId, TaskId)> = waits
            .iter()
            .map(|(waiting, needed)| (waiting.id, needed.id))
            .collect();
        rank_ready_work(&open, &waits, at(NOW))
    }

    /// Today is Dec 12, so work due through Dec 19 is due soon.
    fn at(now: i64) -> RankedAt {
        RankedAt {
            now,
            today: day("2026-12-12"),
            soon: day("2026-12-19"),
        }
    }

    fn day(value: &str) -> TaskDueDate {
        value.parse().unwrap()
    }

    fn due(work: RankedWork, on: &str) -> RankedWork {
        RankedWork {
            due_on: Some(day(on)),
            ..work
        }
    }

    /// A task a release waits for stands by every task that release carries,
    /// and by the work behind those, and says how many it holds up.
    #[test]
    fn a_task_a_release_waits_for_is_ranked_with_all_the_release_carries() {
        let fix = ready(TaskPriority::Low, 0);
        let normal = ready(TaskPriority::Normal, 0);
        let shipped_next = [
            merged(TaskPriority::Normal),
            merged(TaskPriority::High),
            merged(TaskPriority::Low),
        ];
        let behind = blocked(TaskPriority::Normal);
        let [first, second, third] = &shipped_next;
        let open = [&fix, &normal, first, second, third, &behind];
        let ranked = places(&open, &[(first, &fix), (second, &fix), (third, &fix)]);
        assert_eq!(
            ranked.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [fix.id, normal.id],
            "merged work gets no place of its own"
        );
        assert_eq!(ranked[0].1.frees, 3);
        assert_eq!(
            ranked[0].1.reason,
            "low priority, needed by high work, holds up the release of 3 tasks"
        );
        // A task that waits on one of them waits on the fix too.
        let ranked = places(&open, &[(first, &fix), (&behind, first)]);
        let place = &ranked.iter().find(|(id, _)| *id == fix.id).unwrap().1;
        assert_eq!(
            place.reason,
            "low priority, needed by normal work, 1 task waits on it, holds up the release of 1 task"
        );
    }

    #[test]
    fn priority_decides_before_how_long_a_task_has_waited() {
        let low = ready(TaskPriority::Low, 1);
        let normal = ready(TaskPriority::Normal, 1);
        let high = ready(TaskPriority::High, 0);
        let urgent = ready(TaskPriority::Urgent, 0);
        assert_eq!(
            order(&[&low, &normal, &high, &urgent], &[]),
            [urgent.id, high.id, normal.id, low.id]
        );
    }

    #[test]
    fn within_a_step_the_task_that_frees_the_most_goes_first_then_the_longest_wait() {
        let older = ready(TaskPriority::Normal, 1);
        let newer = ready(TaskPriority::Normal, 0);
        let frees = ready(TaskPriority::Normal, 0);
        let held = blocked(TaskPriority::Normal);
        let ranked = places(&[&newer, &older, &frees, &held], &[(&held, &frees)]);
        assert_eq!(
            ranked.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [frees.id, older.id, newer.id],
            "the blocked task has no place of its own"
        );
        assert_eq!(ranked[0].1.reason, "normal priority, 1 task waits on it");
    }

    /// The pinned posts case: a chain, where the important task is two links
    /// away from the one that can start.
    #[test]
    fn a_task_stands_as_high_as_anything_waiting_on_it_through_a_chain() {
        let high = ready(TaskPriority::High, 0);
        let low = ready(TaskPriority::Low, 0);
        let middle = blocked(TaskPriority::Low);
        let urgent = blocked(TaskPriority::Urgent);
        let ranked = places(
            &[&high, &low, &middle, &urgent],
            &[(&middle, &low), (&urgent, &middle)],
        );
        assert_eq!(ranked[0].0, low.id);
        assert_eq!(ranked[0].1.tier, ReadyTier::Urgent);
        assert_eq!(ranked[0].1.frees, 2);
        assert_eq!(
            ranked[0].1.reason,
            "low priority, needed by urgent work, 2 tasks wait on it"
        );
    }

    #[test]
    fn a_new_dependent_changes_the_rank_and_its_end_changes_it_back() {
        let first = ready(TaskPriority::Normal, 1);
        let second = ready(TaskPriority::Normal, 0);
        let waiting = blocked(TaskPriority::High);
        assert_eq!(
            order(&[&first, &second, &waiting], &[]),
            [first.id, second.id]
        );
        assert_eq!(
            order(&[&first, &second, &waiting], &[(&waiting, &second)]),
            [second.id, first.id]
        );
        // The waiting task finished: it is no longer open, so its link lends
        // nothing.
        assert_eq!(
            order(&[&first, &second], &[(&waiting, &second)]),
            [first.id, second.id]
        );
    }

    #[test]
    fn a_loop_of_links_ends_and_counts_each_task_once() {
        let one = ready(TaskPriority::Normal, 0);
        let two = ready(TaskPriority::High, 0);
        let ranked = places(&[&one, &two], &[(&one, &two), (&two, &one)]);
        assert!(ranked.iter().all(|(_, place)| place.frees == 1));
        assert!(
            ranked
                .iter()
                .all(|(_, place)| place.tier == ReadyTier::High)
        );
    }

    #[test]
    fn each_two_days_in_ready_is_one_step_up() {
        let tier = |priority, days| places(&[&ready(priority, days)], &[])[0].1.tier;
        assert_eq!(tier(TaskPriority::Low, 1), ReadyTier::Low);
        assert_eq!(tier(TaskPriority::Low, 2), ReadyTier::Normal);
        assert_eq!(tier(TaskPriority::Low, 4), ReadyTier::High);
        assert_eq!(tier(TaskPriority::Low, 6), ReadyTier::WaitedTooLong);
        assert_eq!(tier(TaskPriority::Low, 60), ReadyTier::WaitedTooLong);
        assert_eq!(tier(TaskPriority::Normal, 4), ReadyTier::WaitedTooLong);
        assert_eq!(tier(TaskPriority::Urgent, 60), ReadyTier::Urgent);
        let aged = ready(TaskPriority::Low, 5);
        assert_eq!(
            places(&[&aged], &[])[0].1.reason,
            "low priority, Ready 5 days"
        );
    }

    /// The rule a plain sort by priority broke: a steady arrival of high work,
    /// each piece freeing others, never holds a low task back for good.
    #[test]
    fn a_low_task_is_taken_however_much_high_work_keeps_arriving() {
        let low = ready(TaskPriority::Low, 0);
        let held = blocked(TaskPriority::High);
        let mut queue = vec![low.clone(), held.clone()];
        let mut waits = Vec::new();
        for hour in 0.. {
            let now = NOW + hour * 60 * 60;
            // Two high tasks arrive for every one that is taken.
            for _ in 0..2 {
                let mut high = ready(TaskPriority::High, 0);
                high.ready.as_mut().unwrap().since = now;
                waits.push((held.id, high.id));
                queue.push(high);
            }
            let (taken, _) = rank_ready_work(&queue, &waits, at(now))[0];
            if taken == low.id {
                assert!(hour <= 8 * 24, "taken after {hour} hours");
                return;
            }
            queue.retain(|work| work.id != taken);
            assert!(hour < 30 * 24, "the low task was never taken");
        }
    }

    #[test]
    fn the_operators_placing_goes_before_queens_and_the_latest_first() {
        let placed = |by, sequence| RankedWork {
            placing: Some(ReadyPlacing { by, sequence }),
            ..ready(TaskPriority::Low, 0)
        };
        let urgent = ready(TaskPriority::Urgent, 9);
        let queens = placed(ReadyPlacedBy::Queen, 9);
        let first = placed(ReadyPlacedBy::Operator, 3);
        let latest = placed(ReadyPlacedBy::Operator, 4);
        let ranked = places(&[&urgent, &queens, &first, &latest], &[]);
        assert_eq!(
            ranked.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [latest.id, first.id, queens.id, urgent.id]
        );
        assert_eq!(ranked[0].1.reason, "placed by the operator");
        assert_eq!(ranked[2].1.placed_by, Some(ReadyPlacedBy::Queen));
    }

    /// A placed task that cannot start yet puts what it waits on first.
    #[test]
    fn placing_a_blocked_task_puts_what_it_waits_on_first() {
        let urgent = ready(TaskPriority::Urgent, 0);
        let needed = ready(TaskPriority::Low, 0);
        let placed = RankedWork {
            placing: Some(ReadyPlacing {
                by: ReadyPlacedBy::Operator,
                sequence: 1,
            }),
            ..blocked(TaskPriority::Normal)
        };
        let ranked = places(&[&urgent, &needed, &placed], &[(&placed, &needed)]);
        assert_eq!(ranked[0].0, needed.id);
        assert_eq!(
            ranked[0].1.reason,
            "needed by work the operator placed, 1 task waits on it"
        );
        assert_eq!(ranked[0].1.placed_by, None, "nobody placed this one itself");
    }

    /// The wrong-language page: its priority did not say that people see it.
    #[test]
    fn work_broken_for_people_goes_as_urgent_whatever_its_priority() {
        let high = due(ready(TaskPriority::High, 0), "2026-12-13");
        let broken = RankedWork {
            impact: Some(TaskImpact::BrokenNow),
            ..ready(TaskPriority::Normal, 0)
        };
        let needed = ready(TaskPriority::Low, 0);
        let hole = RankedWork {
            impact: Some(TaskImpact::Security),
            ..blocked(TaskPriority::Normal)
        };
        let launch = RankedWork {
            impact: Some(TaskImpact::DatedLaunch),
            ..ready(TaskPriority::Normal, 0)
        };
        let ranked = places(
            &[&high, &launch, &broken, &needed, &hole],
            &[(&hole, &needed)],
        );
        assert_eq!(
            ranked
                .iter()
                .map(|(id, place)| (*id, place.reason.as_str()))
                .collect::<Vec<_>>(),
            [
                (
                    needed.id,
                    "needed by work that is a security risk, 1 task waits on it"
                ),
                (broken.id, "broken for people now"),
                (high.id, "due Dec 13"),
                (launch.id, "normal priority"),
            ]
        );
    }

    #[test]
    fn work_due_soon_goes_before_high_work_and_by_its_date() {
        let high = ready(TaskPriority::High, 1);
        let old = ready(TaskPriority::Low, 30);
        let later = due(ready(TaskPriority::High, 0), "2026-12-20");
        let last_soon = due(ready(TaskPriority::Low, 0), "2026-12-19");
        let today = due(ready(TaskPriority::Low, 0), "2026-12-12");
        let missed = due(ready(TaskPriority::Normal, 0), "2026-12-10");
        let ranked = places(&[&high, &old, &later, &last_soon, &today, &missed], &[]);
        assert_eq!(
            ranked
                .iter()
                .map(|(id, place)| (*id, place.reason.as_str()))
                .collect::<Vec<_>>(),
            [
                (missed.id, "overdue since Dec 10"),
                (today.id, "due today"),
                (last_soon.id, "due Dec 19"),
                (old.id, "low priority, Ready 30 days"),
                // Not due soon yet, so its date only breaks the tie.
                (later.id, "high priority"),
                (high.id, "high priority"),
            ]
        );
    }

    /// The pinned posts case: the date is two links away.
    #[test]
    fn a_due_date_reaches_what_it_waits_on_and_moves_with_it() {
        let first = due(ready(TaskPriority::Low, 0), "2026-12-16");
        let needed = ready(TaskPriority::Low, 0);
        let middle = blocked(TaskPriority::Low);
        let launch = due(blocked(TaskPriority::Normal), "2026-12-15");
        let waits = [(&middle, &needed), (&launch, &middle)];
        let ranked = places(&[&first, &needed, &middle, &launch], &waits);
        assert_eq!(ranked[0].0, needed.id);
        assert_eq!(
            ranked[0].1.reason,
            "needed by work due Dec 15, 2 tasks wait on it"
        );
        let moved = due(launch.clone(), "2026-12-18");
        let waits = [(&middle, &needed), (&moved, &middle)];
        assert_eq!(
            order(&[&first, &needed, &middle, &moved], &waits),
            [first.id, needed.id]
        );
        let cleared = RankedWork {
            due_on: None,
            ..launch
        };
        let waits = [(&middle, &needed), (&cleared, &middle)];
        assert_eq!(
            places(&[&first, &needed, &middle, &cleared], &waits)[1]
                .1
                .tier,
            ReadyTier::Normal
        );
    }

    #[test]
    fn each_queue_counts_its_own_places() {
        let mut other = ready(TaskPriority::High, 0);
        other.ready.as_mut().unwrap().queue = Some("website".to_owned());
        let first = ready(TaskPriority::Normal, 0);
        let second = ready(TaskPriority::Low, 0);
        let ranked = places(&[&second, &first, &other], &[]);
        assert_eq!(
            ranked
                .iter()
                .map(|(id, place)| (*id, place.place, place.queue_place))
                .collect::<Vec<_>>(),
            [(other.id, 1, 1), (first.id, 2, 1), (second.id, 3, 2)]
        );
    }
}
